use super::*;
use serde_json::{json, Value};
use std::{
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    time::Duration,
};

fn read_request(socket: &mut TcpStream) -> (String, Value) {
    socket
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let mut bytes = Vec::new();
    let mut buffer = [0; 4096];
    let header_end = loop {
        let count = socket.read(&mut buffer).unwrap();
        assert!(count > 0);
        bytes.extend_from_slice(&buffer[..count]);
        if let Some(end) = bytes.windows(4).position(|part| part == b"\r\n\r\n") {
            break end + 4;
        }
    };
    let header = String::from_utf8(bytes[..header_end].to_vec()).unwrap();
    let length = header
        .lines()
        .find_map(|line| {
            let (name, value) = line.split_once(':')?;
            name.eq_ignore_ascii_case("content-length")
                .then(|| value.trim().parse::<usize>().unwrap())
        })
        .unwrap();
    while bytes.len() < header_end + length {
        let count = socket.read(&mut buffer).unwrap();
        assert!(count > 0);
        bytes.extend_from_slice(&buffer[..count]);
    }
    (
        header,
        serde_json::from_slice(&bytes[header_end..header_end + length]).unwrap(),
    )
}

fn respond(socket: &mut TcpStream, status: &str, body: &str) {
    write!(socket, "HTTP/1.1 {status}\r\nContent-Length: {}\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
}

fn event(delta: Value, reason: Value) -> String {
    format!(
        "data: {}\n\n",
        json!({"choices":[{"delta":delta,"finish_reason":reason}]})
    )
}

fn answer(text: &str) -> String {
    event(json!({"content":text}), json!("stop")) + "data: [DONE]\n\n"
}

fn route(address: &str, model: &str, key: &str) -> Result<ResolvedGateway, String> {
    Ok(ResolvedGateway {
        base_url: format!("{address}/v1"),
        model: model.into(),
        api_key: key.into(),
    })
}

fn routes(address: &str) -> ExplainRoutes {
    ExplainRoutes {
        chat_primary: route(address, "deepseek-chat", "fixture-chat-key"),
        chat_backup: None,
        search_primary: route(address, "search-model", "fixture-search-key"),
        search_backup: None,
    }
}

fn input() -> ExplainInput {
    ExplainInput {
        term: "虚拟内存".into(),
        question: "请解释".into(),
        history: vec![],
        target_language: "zh".into(),
    }
}

fn client() -> reqwest::Client {
    reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(6))
        .build()
        .unwrap()
}

#[test]
fn explanation_streams_without_search_and_carries_complete_history() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let server = std::thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        let (header, body) = read_request(&mut socket);
        assert!(header.starts_with("POST /v1/chat/completions "));
        assert!(header.contains("Bearer fixture-chat-key"));
        assert_eq!(body["model"], "deepseek-chat");
        assert_eq!(body["stream"], true);
        assert_eq!(body["tool_choice"], "auto");
        assert_eq!(body["tools"][0]["function"]["name"], "web_search");
        assert_eq!(body["messages"][2]["content"], "上一轮完整解释");
        assert!(body["messages"].to_string().contains("虚拟内存"));
        respond(&mut socket, "200 OK", &answer("虚拟内存是地址空间的抽象。"));
    });
    let mut request = input();
    request.history.push(ExplainHistoryTurn {
        question: "它是什么？".into(),
        answer: "上一轮完整解释".into(),
        sources: vec![],
    });
    let (_sender, cancel) = tokio::sync::watch::channel(false);
    let mut events = Vec::new();
    let result = tauri::async_runtime::block_on(explain(
        &client(),
        routes(&address),
        request,
        "first",
        cancel,
        |event| {
            events.push(event);
            Ok(())
        },
    ))
    .unwrap();
    assert_eq!(result.text, "虚拟内存是地址空间的抽象。");
    assert!(result.sources.is_empty());
    assert!(events.iter().any(|event| matches!(&event.change, ExplanationChange::Delta {delta} if delta == "虚拟内存是地址空间的抽象。")));
    assert!(events.iter().all(|event| event.request_id == "first"));
    server.join().unwrap();
}

fn search_call(id: &str, query: &str) -> String {
    event(
        json!({"tool_calls":[{"index":0,"id":id,"type":"function","function":{"name":"web_search","arguments":format!("{{\"query\":\"{query}\"}}")}}]}),
        json!("tool_calls"),
    )
}

fn search_result() -> String {
    json!({"content":[
        {"type":"text","text":"摘要","citations":[{"url":"https://example.com/memory","cited_text":"地址空间与物理内存解耦"}]},
        {"type":"server_tool_use","input":{"query":"虚拟内存 实际检索"}},
        {"type":"web_search_tool_result","content":[
            {"type":"web_search_result","title":"虚拟内存说明","url":"https://example.com/memory"},
            {"type":"web_search_result","title":"不安全链接","url":"javascript:alert(1)"}
        ]}
    ]}).to_string()
}

#[test]
fn fragmented_tools_search_anthropic_endpoint_and_return_actual_sources_to_chat() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let server = std::thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        read_request(&mut socket);
        let tool_stream = event(
            json!({"tool_calls":[{"index":0,"id":"call_1","type":"function","function":{"name":"web_","arguments":"{\"que"}}]}),
            Value::Null,
        ) + &event(
            json!({"tool_calls":[{"index":0,"function":{"name":"search","arguments":"ry\":\"虚拟内存\"}"}}]}),
            json!("tool_calls"),
        );
        respond(&mut socket, "200 OK", &tool_stream);
        let (mut socket, _) = listener.accept().unwrap();
        let (header, body) = read_request(&mut socket);
        assert!(header.starts_with("POST /v1/search/messages "));
        assert!(header.contains("Bearer fixture-search-key"));
        assert!(!header.contains("fixture-chat-key"));
        assert_eq!(body["model"], "search-model");
        assert_eq!(body["stream"], false);
        assert_eq!(body["max_tokens"], 256);
        assert_eq!(body["tools"][0]["type"], "web_search_20250305");
        assert_eq!(body["messages"][0]["content"], "虚拟内存");
        respond(&mut socket, "200 OK", &search_result());
        let (mut socket, _) = listener.accept().unwrap();
        let (_, body) = read_request(&mut socket);
        let messages = body["messages"].as_array().unwrap();
        let tool = messages.last().unwrap();
        assert_eq!(tool["role"], "tool");
        assert_eq!(tool["tool_call_id"], "call_1");
        assert_eq!(
            serde_json::from_str::<Value>(tool["content"].as_str().unwrap()).unwrap()["query"],
            "虚拟内存 实际检索"
        );
        assert!(tool["content"]
            .as_str()
            .unwrap()
            .contains("地址空间与物理内存解耦"));
        assert!(!tool["content"].as_str().unwrap().contains("javascript:"));
        respond(&mut socket, "200 OK", &answer("检索后解释。"));
    });
    let (_sender, cancel) = tokio::sync::watch::channel(false);
    let mut events = Vec::new();
    let result = tauri::async_runtime::block_on(explain(
        &client(),
        routes(&address),
        input(),
        "tools",
        cancel,
        |event| {
            events.push(event);
            Ok(())
        },
    ))
    .unwrap();
    assert_eq!(result.text, "检索后解释。");
    assert_eq!(result.sources.len(), 1);
    assert_eq!(result.sources[0].url, "https://example.com/memory");
    assert_eq!(
        result.sources[0].snippet.as_deref(),
        Some("地址空间与物理内存解耦")
    );
    assert!(events.iter().any(|event| matches!(&event.change, ExplanationChange::Status {message} if message.contains("搜索中"))));
    assert!(events.iter().any(
        |event| matches!(&event.change, ExplanationChange::Sources {sources} if sources.len() == 1)
    ));
    server.join().unwrap();
}

#[test]
fn interrupted_chat_resets_answer_and_backup_reuses_successful_search_material() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let server = std::thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        read_request(&mut socket);
        respond(
            &mut socket,
            "200 OK",
            &search_call("first_search", "虚拟内存"),
        );
        let (mut socket, _) = listener.accept().unwrap();
        read_request(&mut socket);
        respond(&mut socket, "200 OK", &search_result());
        let (mut socket, _) = listener.accept().unwrap();
        read_request(&mut socket);
        respond(
            &mut socket,
            "200 OK",
            &event(json!({"content":"主模型半截"}), Value::Null),
        );
        let (mut socket, _) = listener.accept().unwrap();
        let (header, body) = read_request(&mut socket);
        assert!(header.starts_with("POST /v1/chat/completions "));
        assert!(header.contains("Bearer fixture-backup-chat-key"));
        assert!(!header.contains("fixture-chat-key\r"));
        assert_eq!(body["model"], "backup-chat");
        assert!(body["messages"]
            .to_string()
            .contains("地址空间与物理内存解耦"));
        assert!(!body["messages"].to_string().contains("主模型半截"));
        respond(&mut socket, "200 OK", &answer("备用完整回答"));
    });
    let mut configured = routes(&address);
    configured.chat_backup = Some(route(&address, "backup-chat", "fixture-backup-chat-key"));
    let (_sender, cancel) = tokio::sync::watch::channel(false);
    let mut events = Vec::new();
    let result = tauri::async_runtime::block_on(explain(
        &client(),
        configured,
        input(),
        "fallback",
        cancel,
        |event| {
            events.push(event);
            Ok(())
        },
    ))
    .unwrap();
    assert_eq!(result.text, "备用完整回答");
    assert_eq!(result.sources.len(), 1);
    let reset = events
        .iter()
        .position(|event| matches!(event.change, ExplanationChange::Reset))
        .unwrap();
    assert!(events[..reset].iter().any(
        |event| matches!(&event.change, ExplanationChange::Delta { delta } if delta == "主模型半截")
    ));
    assert!(events[reset + 1..].iter().any(|event| matches!(&event.change, ExplanationChange::Delta { delta } if delta == "备用完整回答")));
    assert_eq!(
        events
            .iter()
            .filter(|event| matches!(event.change, ExplanationChange::Reset))
            .count(),
        1
    );
    server.join().unwrap();
}

#[test]
fn each_query_uses_its_search_backup_and_empty_results_are_valid() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let server = std::thread::spawn(move || {
        for (id, query) in [("query_1", "虚拟内存"), ("query_2", "地址空间")] {
            let (mut socket, _) = listener.accept().unwrap();
            let (header, body) = read_request(&mut socket);
            assert!(header.contains("Bearer fixture-chat-key"));
            if id == "query_2" {
                assert!(body["messages"].to_string().contains("sources\\\":[]"));
            }
            respond(&mut socket, "200 OK", &search_call(id, query));
            let (mut socket, _) = listener.accept().unwrap();
            let (header, _) = read_request(&mut socket);
            assert!(header.starts_with("POST /v1/search/messages "));
            assert!(header.contains("Bearer fixture-search-key"));
            respond(
                &mut socket,
                "503 Service Unavailable",
                "do not expose fixture-search-key",
            );
            let (mut socket, _) = listener.accept().unwrap();
            let (header, body) = read_request(&mut socket);
            assert!(header.starts_with("POST /v1/search/messages "));
            assert!(header.contains("Bearer fixture-backup-search-key"));
            assert!(!header.contains("Bearer fixture-search-key"));
            assert_eq!(body["model"], "backup-search");
            let result = if id == "query_1" {
                r#"{"content":[{"type":"web_search_tool_result","content":[]}]}"#.to_string()
            } else {
                search_result()
            };
            respond(&mut socket, "200 OK", &result);
        }
        let (mut socket, _) = listener.accept().unwrap();
        let (header, body) = read_request(&mut socket);
        assert!(header.contains("Bearer fixture-chat-key"));
        assert_eq!(body["tool_choice"], "none");
        respond(&mut socket, "200 OK", &answer("两次检索后的解释"));
    });
    let mut configured = routes(&address);
    configured.search_backup = Some(route(
        &address,
        "backup-search",
        "fixture-backup-search-key",
    ));
    let (_sender, cancel) = tokio::sync::watch::channel(false);
    let mut events = Vec::new();
    let result = tauri::async_runtime::block_on(explain(
        &client(),
        configured,
        input(),
        "search-backup",
        cancel,
        |event| {
            events.push(event);
            Ok(())
        },
    ))
    .unwrap();
    assert_eq!(result.text, "两次检索后的解释");
    assert_eq!(result.sources.len(), 1);
    assert_eq!(events.iter().filter(|event| matches!(&event.change, ExplanationChange::Status { message } if message == "已切换备用搜索")).count(), 2);
    assert!(!events
        .iter()
        .any(|event| matches!(event.change, ExplanationChange::Reset)));
    server.join().unwrap();
}

#[test]
fn invalid_local_inputs_are_rejected_before_any_network_or_fallback() {
    for (term, question, expected) in [
        ("".to_string(), "请解释".to_string(), "名词"),
        ("词".repeat(5001), "请解释".to_string(), "5000"),
        ("虚拟内存".to_string(), "问".repeat(2001), "2000"),
    ] {
        let mut request = input();
        request.term = term;
        request.question = question;
        let mut configured = routes("http://127.0.0.1:1");
        configured.chat_backup = Some(route("http://127.0.0.1:1", "backup", "backup-key"));
        let (_sender, cancel) = tokio::sync::watch::channel(false);
        let mut events = Vec::new();
        let error = tauri::async_runtime::block_on(explain(
            &client(),
            configured,
            request,
            "invalid",
            cancel,
            |event| {
                events.push(event);
                Ok(())
            },
        ))
        .unwrap_err();
        assert!(error.contains(expected), "{error}");
        assert!(events.is_empty());
    }
}

#[test]
fn explanation_bounds_sse_events_answer_text_and_tool_arguments() {
    let oversized_event = format!("data: {{\"padding\":\"{}\"}}\n\n", "x".repeat(256 * 1024));
    let oversized_answer =
        event(json!({"content":"x".repeat(65536)}), Value::Null) + &answer(&"y".repeat(65537));
    let oversized_arguments = event(
        json!({"tool_calls":[{"index":0,"id":"too_large","function":{"name":"web_search","arguments":"x".repeat(8193)}}]}),
        json!("tool_calls"),
    );
    for (body, expected) in [
        (oversized_event, "流式事件过大"),
        (oversized_answer, "解释正文过大"),
        (oversized_arguments, "工具参数过大"),
    ] {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            read_request(&mut socket);
            respond(&mut socket, "200 OK", &body);
        });
        let (_sender, cancel) = tokio::sync::watch::channel(false);
        let error = tauri::async_runtime::block_on(explain(
            &client(),
            routes(&address),
            input(),
            "bounded",
            cancel,
            |_| Ok(()),
        ))
        .unwrap_err();
        assert!(error.contains(expected), "{error}");
        server.join().unwrap();
    }
}

#[test]
fn backup_keeps_its_route_and_a_repeated_successful_query_uses_cached_material() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let server = std::thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        read_request(&mut socket);
        respond(
            &mut socket,
            "200 OK",
            &search_call("primary_call", "虚拟内存"),
        );
        let (mut socket, _) = listener.accept().unwrap();
        read_request(&mut socket);
        respond(&mut socket, "200 OK", &search_result());
        let (mut socket, _) = listener.accept().unwrap();
        read_request(&mut socket);
        respond(&mut socket, "503 Service Unavailable", "fixture-chat-key");
        let (mut socket, _) = listener.accept().unwrap();
        let (header, _) = read_request(&mut socket);
        assert!(header.contains("Bearer fixture-backup-chat-key"));
        respond(
            &mut socket,
            "200 OK",
            &search_call("backup_call", "虚拟内存"),
        );
        let (mut socket, _) = listener.accept().unwrap();
        let (header, body) = read_request(&mut socket);
        assert!(header.starts_with("POST /v1/chat/completions "), "{header}");
        assert!(header.contains("Bearer fixture-backup-chat-key"));
        assert_eq!(body["tool_choice"], "none");
        assert!(body["messages"]
            .to_string()
            .contains("地址空间与物理内存解耦"));
        respond(&mut socket, "200 OK", &answer("复用材料的完整回答"));
    });
    let mut configured = routes(&address);
    configured.chat_backup = Some(route(&address, "backup-chat", "fixture-backup-chat-key"));
    let (_sender, cancel) = tokio::sync::watch::channel(false);
    let result = tauri::async_runtime::block_on(explain(
        &client(),
        configured,
        input(),
        "reuse",
        cancel,
        |_| Ok(()),
    ))
    .unwrap();
    assert_eq!(result.text, "复用材料的完整回答");
    assert_eq!(result.sources.len(), 1);
    server.join().unwrap();
}

#[test]
fn stopping_cancels_pending_chat_and_search_without_either_backup() {
    for during_search in [false, true] {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let (sender, cancel) = tokio::sync::watch::channel(false);
        let server = std::thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            read_request(&mut socket);
            if during_search {
                respond(
                    &mut socket,
                    "200 OK",
                    &search_call("waiting_search", "虚拟内存"),
                );
                let (mut search, _) = listener.accept().unwrap();
                let (header, _) = read_request(&mut search);
                assert!(header.starts_with("POST /v1/search/messages "));
                socket = search;
            }
            sender.send(true).unwrap();
            // The in-flight request must be dropped, not kept alive until a timeout.
            let mut byte = [0];
            assert_eq!(socket.read(&mut byte).unwrap(), 0);
            listener.set_nonblocking(true).unwrap();
            assert!(
                matches!(listener.accept(), Err(error) if error.kind() == std::io::ErrorKind::WouldBlock)
            );
        });
        let mut configured = routes(&address);
        configured.chat_backup = Some(route(&address, "backup-chat", "fixture-backup-chat-key"));
        configured.search_backup = Some(route(
            &address,
            "backup-search",
            "fixture-backup-search-key",
        ));
        let mut events = Vec::new();
        let error = tauri::async_runtime::block_on(explain(
            &client(),
            configured,
            input(),
            "cancel",
            cancel,
            |event| {
                events.push(event);
                Ok(())
            },
        ))
        .unwrap_err();
        assert_eq!(error, "解释已取消");
        assert!(!events.iter().any(|event| matches!(&event.change, ExplanationChange::Status { message } if message.contains("备用"))));
        server.join().unwrap();
    }
}

#[test]
fn failed_search_never_falls_back_to_chat_and_error_bodies_cannot_leak_keys() {
    for with_backup in [false, true] {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            read_request(&mut socket);
            respond(
                &mut socket,
                "200 OK",
                &search_call("failed_search", "虚拟内存"),
            );
            for _ in 0..if with_backup { 2 } else { 1 } {
                let (mut socket, _) = listener.accept().unwrap();
                let (header, _) = read_request(&mut socket);
                assert!(header.starts_with("POST /v1/search/messages "));
                respond(
                    &mut socket,
                    "401 Unauthorized",
                    "fixture-search-key fixture-backup-search-key",
                );
            }
        });
        let mut configured = routes(&address);
        configured.chat_backup = Some(route(&address, "backup-chat", "fixture-backup-chat-key"));
        if with_backup {
            configured.search_backup = Some(route(
                &address,
                "backup-search",
                "fixture-backup-search-key",
            ));
        }
        let (_sender, cancel) = tokio::sync::watch::channel(false);
        let mut events = Vec::new();
        let error = tauri::async_runtime::block_on(explain(
            &client(),
            configured,
            input(),
            "failed-search",
            cancel,
            |event| {
                events.push(event);
                Ok(())
            },
        ))
        .unwrap_err();
        assert!(error.contains("认证失败"));
        assert!(!error.contains("fixture-"));
        assert!(!events
            .iter()
            .any(|event| matches!(event.change, ExplanationChange::Reset)));
        assert!(!events.iter().any(|event| matches!(&event.change, ExplanationChange::Status { message } if message == "已切换备用模型")));
        server.join().unwrap();
    }
}

#[test]
fn unknown_incomplete_and_over_budget_tools_do_not_execute_or_switch_routes() {
    let unknown = event(
        json!({"tool_calls":[{"index":0,"id":"bad","function":{"name":"run_command","arguments":"{}"}}]}),
        json!("tool_calls"),
    );
    let incomplete = event(
        json!({"tool_calls":[{"index":0,"id":"bad","function":{"name":"web_search","arguments":"{\"query\":"}}]}),
        json!("tool_calls"),
    );
    let over_budget = event(
        json!({"tool_calls":[{"index":2,"id":"third","function":{"name":"web_search","arguments":"{}"}}]}),
        json!("tool_calls"),
    );
    for body in [unknown, incomplete, over_budget] {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            read_request(&mut socket);
            respond(&mut socket, "200 OK", &body);
        });
        let mut configured = routes(&address);
        configured.chat_backup = Some(route(&address, "backup-chat", "fixture-backup-chat-key"));
        let (_sender, cancel) = tokio::sync::watch::channel(false);
        let mut events = Vec::new();
        let error = tauri::async_runtime::block_on(explain(
            &client(),
            configured,
            input(),
            "bad-tool",
            cancel,
            |event| {
                events.push(event);
                Ok(())
            },
        ))
        .unwrap_err();
        assert!(!error.contains("连接"), "{error}");
        assert!(events.is_empty());
        server.join().unwrap();
    }
}

#[test]
fn source_links_allow_http_queries_and_fragments_but_reject_all_user_information() {
    assert_eq!(
        source_url("https://example.com/page?q=memory#definition")
            .unwrap()
            .as_str(),
        "https://example.com/page?q=memory#definition"
    );
    for url in [
        "file:///C:/secret",
        "javascript:alert(1)",
        "https://user@example.com/",
        "https://:password@example.com/",
        "https://@example.com/",
        "https://example.com/\npath",
        "https://example.com\\other",
    ] {
        assert!(source_url(url).is_err(), "{url}");
    }
}

#[test]
fn chat_accepts_sse_cr_line_endings_and_replaces_an_empty_primary_with_backup() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let server = std::thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        read_request(&mut socket);
        respond(&mut socket, "200 OK", &answer(""));
        let (mut socket, _) = listener.accept().unwrap();
        let (header, _) = read_request(&mut socket);
        assert!(header.contains("Bearer fixture-backup-chat-key"));
        let body = event(json!({"content":"完整备用解释"}), json!("stop")).replace('\n', "\r");
        respond(&mut socket, "200 OK", &body);
    });
    let mut configured = routes(&address);
    configured.chat_backup = Some(route(&address, "backup-chat", "fixture-backup-chat-key"));
    let (_sender, cancel) = tokio::sync::watch::channel(false);
    let result = tauri::async_runtime::block_on(explain(
        &client(),
        configured,
        input(),
        "cr",
        cancel,
        |_| Ok(()),
    ))
    .unwrap();
    assert_eq!(result.text, "完整备用解释");
    server.join().unwrap();
}

#[test]
fn chat_redirects_are_not_followed_and_exhausted_backup_reports_its_failure() {
    for with_backup in [false, true] {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let redirect = format!("{address}/leak");
        let server = std::thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            read_request(&mut socket);
            write!(socket, "HTTP/1.1 302 Found\r\nLocation: {redirect}\r\nContent-Length: 16\r\nConnection: close\r\n\r\nfixture-chat-key").unwrap();
            if with_backup {
                let (mut socket, _) = listener.accept().unwrap();
                let (header, _) = read_request(&mut socket);
                assert!(header.starts_with("POST /v1/chat/completions "));
                assert!(header.contains("Bearer fixture-backup-chat-key"));
                respond(
                    &mut socket,
                    "503 Service Unavailable",
                    "fixture-backup-chat-key",
                );
            }
        });
        let mut configured = routes(&address);
        if with_backup {
            configured.chat_backup =
                Some(route(&address, "backup-chat", "fixture-backup-chat-key"));
        }
        let (_sender, cancel) = tokio::sync::watch::channel(false);
        let error = tauri::async_runtime::block_on(explain(
            &client(),
            configured,
            input(),
            "chat-error",
            cancel,
            |_| Ok(()),
        ))
        .unwrap_err();
        assert!(
            error.contains(if with_backup {
                "备用解释模型失败"
            } else {
                "重定向"
            }),
            "{error}"
        );
        assert!(!error.contains("fixture-"));
        server.join().unwrap();
    }
}

#[test]
fn first_delta_is_immediate_and_a_stale_window_callback_does_not_use_backup() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let (first_tx, first_rx) = std::sync::mpsc::channel();
    let server = std::thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        read_request(&mut socket);
        socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n").unwrap();
        let first = event(json!({"content":"首块"}), Value::Null);
        write!(socket, "{:X}\r\n{}\r\n", first.len(), first).unwrap();
        socket.flush().unwrap();
        first_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    });
    let mut configured = routes(&address);
    configured.chat_backup = Some(route(&address, "backup-chat", "fixture-backup-chat-key"));
    let (_sender, cancel) = tokio::sync::watch::channel(false);
    let mut events = Vec::new();
    let error = tauri::async_runtime::block_on(explain(
        &client(),
        configured,
        input(),
        "stale",
        cancel,
        |event| {
            first_tx.send(()).unwrap();
            events.push(event);
            Err("窗口或选区已更新，解释已取消".into())
        },
    ))
    .unwrap_err();
    assert_eq!(error, "窗口或选区已更新，解释已取消");
    assert_eq!(events.len(), 1);
    assert!(matches!(&events[0].change, ExplanationChange::Delta {delta} if delta == "首块"));
    server.join().unwrap();
}
