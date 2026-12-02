use reqwest::Url;
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::PathBuf,
    sync::Mutex,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    #[default]
    Translate,
    Explain,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GatewayConnection {
    pub id: String,
    pub name: String,
    pub base_url: String,
    #[serde(default)]
    pub has_key: bool,
    #[serde(default)]
    pub credential_error: Option<String>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GatewayRoute {
    pub connection_id: String,
    pub model: String,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct GatewayConfig {
    pub connections: Vec<GatewayConnection>,
    pub chat_primary: Option<GatewayRoute>,
    pub chat_backup: Option<GatewayRoute>,
    pub search_primary: Option<GatewayRoute>,
    pub search_backup: Option<GatewayRoute>,
    pub mode: Mode,
}

impl GatewayConfig {
    fn normalized(mut self) -> Result<Self, String> {
        if self.connections.len() > 32 {
            return Err("最多保存 32 个网关接入点".into());
        }
        let mut connection_ids = HashSet::new();
        for connection in &mut self.connections {
            validate_connection_id(&connection.id)?;
            if !connection_ids.insert(connection.id.clone()) {
                return Err("网关接入点 ID 不能重复".into());
            }
            connection.name = connection.name.trim().to_string();
            if connection.name.is_empty()
                || connection.name.chars().count() > 80
                || connection.name.chars().any(char::is_control)
            {
                return Err("请填写网关名称（最多 80 字符）".into());
            }
            connection.base_url = normalize_base_url(&connection.base_url)?;
            connection.has_key = false;
            connection.credential_error = None;
        }
        for route in [
            &mut self.chat_primary,
            &mut self.chat_backup,
            &mut self.search_primary,
            &mut self.search_backup,
        ]
        .into_iter()
        .flatten()
        {
            if !connection_ids.contains(&route.connection_id) {
                return Err("路由引用的网关接入点不存在".into());
            }
            route.model = route.model.trim().to_string();
            if route.model.is_empty()
                || route.model.len() > 256
                || route.model.chars().any(char::is_control)
            {
                return Err("请填写有效的模型 ID（最多 256 字符）".into());
            }
        }
        Ok(self)
    }
}

fn validate_connection_id(id: &str) -> Result<(), String> {
    if id.is_empty()
        || id.len() > 64
        || !id
            .bytes()
            .all(|character| character.is_ascii_alphanumeric() || matches!(character, b'-' | b'_'))
    {
        return Err("网关接入点 ID 无效".into());
    }
    Ok(())
}

trait GatewayCredentials: Send + Sync {
    fn read(&self, account: &str) -> Result<Option<String>, ()>;
    fn write(&self, account: &str, key: &str) -> Result<(), ()>;
    fn delete(&self, account: &str) -> Result<(), ()>;
}

struct NativeCredentials;

fn credential_entry(account: &str) -> Result<keyring_core::Entry, ()> {
    let modifiers = HashMap::from([("persistence", "Local")]);
    keyring_core::Entry::new_with_modifiers(
        crate::SERVICE,
        &format!("gateway:{account}"),
        &modifiers,
    )
    .map_err(|_| ())
}

impl GatewayCredentials for NativeCredentials {
    fn read(&self, account: &str) -> Result<Option<String>, ()> {
        match credential_entry(account)?.get_password() {
            Ok(key) => Ok(Some(key)),
            Err(keyring_core::Error::NoEntry) => Ok(None),
            Err(_) => Err(()),
        }
    }

    fn write(&self, account: &str, key: &str) -> Result<(), ()> {
        credential_entry(account)?.set_password(key).map_err(|_| ())
    }

    fn delete(&self, account: &str) -> Result<(), ()> {
        match credential_entry(account)?.delete_credential() {
            Ok(()) | Err(keyring_core::Error::NoEntry) => Ok(()),
            Err(_) => Err(()),
        }
    }
}

pub struct GatewayStore {
    config: Mutex<Result<GatewayConfig, String>>,
    path: PathBuf,
    credentials: Box<dyn GatewayCredentials>,
}

// Deliberately no Debug/Serialize: request credentials stay inside Rust.
pub struct ResolvedGateway {
    pub base_url: String,
    pub model: String,
    pub api_key: String,
}

impl ResolvedGateway {
    pub fn endpoint(&self, resource: &str) -> Result<String, String> {
        if !matches!(resource, "chat/completions" | "search/messages" | "models") {
            return Err("不支持该网关接口".into());
        }
        Ok(format!(
            "{}/{resource}",
            normalize_base_url(&self.base_url)?
        ))
    }
}

impl GatewayStore {
    pub fn load(path: PathBuf) -> Self {
        Self::with_credentials(path, Box::new(NativeCredentials))
    }

    fn with_credentials(path: PathBuf, credentials: Box<dyn GatewayCredentials>) -> Self {
        let config = match fs::read(&path) {
            Ok(bytes) => serde_json::from_slice::<GatewayConfig>(&bytes)
                .map_err(|_| "网关配置文件无法读取，请重新保存网关设置".to_string())
                .and_then(GatewayConfig::normalized),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                Ok(GatewayConfig::default())
            }
            Err(_) => Err("读取网关配置失败，请重新保存网关设置".into()),
        };
        Self {
            config: Mutex::new(config),
            path,
            credentials,
        }
    }

    fn with_key_status(&self, mut config: GatewayConfig) -> GatewayConfig {
        for connection in &mut config.connections {
            match self.credentials.read(&connection.id) {
                Ok(key) => connection.has_key = key.as_ref().is_some_and(|key| !key.is_empty()),
                Err(()) => {
                    connection.credential_error =
                        Some("读取本机网关凭据失败，请检查 Windows 凭据存储".into())
                }
            }
        }
        config
    }

    pub fn config(&self) -> Result<GatewayConfig, String> {
        let current = self.config.lock().map_err(|_| "读取网关配置失败")?;
        Ok(self.with_key_status(current.clone()?))
    }

    fn persist(&self, config: &GatewayConfig) -> Result<(), String> {
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent).map_err(|_| "创建网关配置目录失败")?;
        }
        let bytes = serde_json::to_vec_pretty(config).map_err(|_| "网关配置格式无效")?;
        let temporary = self.path.with_extension("json.tmp");
        fs::write(&temporary, bytes).map_err(|_| "写入网关配置失败")?;
        fs::rename(&temporary, &self.path).map_err(|_| "保存网关配置失败".to_string())
    }

    pub fn save(&self, config: GatewayConfig) -> Result<GatewayConfig, String> {
        let mut updated = config.normalized()?;
        let mut current = self.config.lock().map_err(|_| "保存网关配置失败")?;
        if let Ok(previous) = &*current {
            // A settings page may have an older mode than the floating window.
            updated.mode = previous.mode;
            for connection in &previous.connections {
                let unchanged = updated
                    .connections
                    .iter()
                    .any(|next| next.id == connection.id && next.base_url == connection.base_url);
                if !unchanged {
                    self.credentials
                        .delete(&connection.id)
                        .map_err(|_| "清除旧地址的网关凭据失败，设置未保存")?;
                }
            }
        }
        self.persist(&updated)?;
        *current = Ok(updated.clone());
        Ok(self.with_key_status(updated))
    }

    pub fn set_preferred_mode(&self, mode: Mode) -> Result<Mode, String> {
        let mut current = self.config.lock().map_err(|_| "保存模式失败")?;
        let mut updated = current.clone()?;
        updated.mode = mode;
        self.persist(&updated)?;
        *current = Ok(updated);
        Ok(mode)
    }

    pub fn set_key(&self, connection_id: &str, api_key: &str) -> Result<(), String> {
        let key = api_key.trim();
        if key.is_empty() || key.len() > 8192 || key.chars().any(char::is_control) {
            return Err("请填写有效的 API Key".into());
        }
        let current = self.config.lock().map_err(|_| "保存网关凭据失败")?;
        let config = current.as_ref().map_err(Clone::clone)?;
        if !config
            .connections
            .iter()
            .any(|connection| connection.id == connection_id)
        {
            return Err("请先保存该网关接入点".into());
        }
        self.credentials
            .write(connection_id, key)
            .map_err(|_| "保存网关凭据失败，请检查 Windows 凭据存储".into())
    }

    pub fn clear_key(&self, connection_id: &str) -> Result<(), String> {
        validate_connection_id(connection_id)?;
        let _current = self.config.lock().map_err(|_| "删除网关凭据失败")?;
        self.credentials
            .delete(connection_id)
            .map_err(|_| "删除网关凭据失败，请检查 Windows 凭据存储".into())
    }

    pub fn resolve_route(&self, route: &GatewayRoute) -> Result<ResolvedGateway, String> {
        let current = self.config.lock().map_err(|_| "读取网关配置失败")?;
        let config = current.as_ref().map_err(Clone::clone)?;
        let connection = config
            .connections
            .iter()
            .find(|connection| connection.id == route.connection_id)
            .ok_or("路由引用的网关接入点不存在")?;
        let key = self
            .credentials
            .read(&connection.id)
            .map_err(|_| "读取本机网关凭据失败")?
            .filter(|key| !key.is_empty())
            .ok_or("请先在网关设置中保存该接入点的 API Key")?;
        Ok(ResolvedGateway {
            base_url: connection.base_url.clone(),
            model: route.model.clone(),
            api_key: key,
        })
    }
}

pub fn normalize_base_url(address: &str) -> Result<String, String> {
    if address.len() > 4096 || address.chars().any(char::is_control) || address.contains('\\') {
        return Err("请填写有效的网关 HTTP(S) 地址".into());
    }
    let mut url = Url::parse(address.trim()).map_err(|_| "请填写有效的网关 HTTP(S) 地址")?;
    if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none() {
        return Err("网关地址只支持 HTTP 或 HTTPS".into());
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err("网关地址不能包含用户名或密码".into());
    }
    if url.query().is_some() || url.fragment().is_some() {
        return Err("网关地址不能包含查询参数或片段".into());
    }
    let path = url.path().trim_end_matches('/');
    let path = if path.ends_with("/v1") {
        path.to_string()
    } else {
        format!("{path}/v1")
    };
    url.set_path(&path);
    Ok(url.to_string().trim_end_matches('/').to_string())
}
#[derive(Serialize)]
pub struct GatewayModel {
    pub id: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub supports_tool_call: Option<bool>,
}

pub fn http_client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .connect_timeout(std::time::Duration::from_secs(15))
        .timeout(std::time::Duration::from_secs(30))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| "创建网关连接失败".into())
}

impl GatewayStore {
    pub async fn fetch_models(&self, connection_id: &str) -> Result<Vec<GatewayModel>, String> {
        let route = GatewayRoute {
            connection_id: connection_id.to_string(),
            model: String::new(),
        };
        let resolved = self.resolve_route(&route)?;
        let client = http_client()?;
        let mut response = client
            .get(resolved.endpoint("models")?)
            .bearer_auth(&resolved.api_key)
            .send()
            .await
            .map_err(|error| {
                if error.is_timeout() {
                    "获取网关模型列表超时，请检查网络"
                } else {
                    "无法连接网关模型列表，请检查地址和网络"
                }
                .to_string()
            })?;
        let status = response.status();
        if !status.is_success() {
            return Err(match status.as_u16() {
                300..=399 => "网关返回重定向，为保护 API Key 未跟随，请填写最终 API 地址".into(),
                400 => "网关模型列表请求无效（HTTP 400），请检查地址".into(),
                401 | 403 => format!(
                    "网关认证失败或无访问权限（HTTP {}），请检查该接入点的 API Key",
                    status.as_u16()
                ),
                429 => "网关请求过快或额度不足（HTTP 429）".into(),
                503 => "网关上游暂不可用（HTTP 503）".into(),
                _ => format!("获取网关模型列表失败（HTTP {}）", status.as_u16()),
            });
        }
        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|_| "读取网关模型列表失败")?
        {
            if body.len() + chunk.len() > 4 * 1024 * 1024 {
                return Err("网关模型列表过大，请手动填写模型 ID".into());
            }
            body.extend_from_slice(&chunk);
        }
        let body: serde_json::Value = serde_json::from_slice(&body)
            .map_err(|_| "网关模型列表格式无法识别，可手动填写模型 ID")?;
        let data = body
            .get("data")
            .and_then(serde_json::Value::as_array)
            .ok_or("网关模型列表缺少 data 数组，可手动填写模型 ID")?;
        let mut models = Vec::new();
        let mut seen = HashSet::new();
        for item in data {
            let Some(id) = item.get("id").and_then(serde_json::Value::as_str) else {
                continue;
            };
            if id.trim().is_empty()
                || id.contains(&resolved.api_key)
                || id.len() > 256
                || id.chars().any(char::is_control)
                || !seen.insert(id.to_string())
            {
                continue;
            }
            let name = item
                .get("name")
                .or_else(|| item.get("display_name"))
                .and_then(serde_json::Value::as_str)
                .unwrap_or(id);
            let name = if name.contains(&resolved.api_key) {
                id
            } else {
                name
            };
            models.push(GatewayModel {
                id: id.to_string(),
                name: name.to_string(),
                supports_tool_call: item
                    .get("supports_tool_call")
                    .and_then(serde_json::Value::as_bool),
            });
        }
        Ok(models)
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gateway_addresses_keep_custom_paths_and_add_v1_once() {
        assert_eq!(
            normalize_base_url("https://example.com/proxy/").unwrap(),
            "https://example.com/proxy/v1"
        );
        assert_eq!(
            normalize_base_url("https://example.com/proxy/v1/").unwrap(),
            "https://example.com/proxy/v1"
        );
        for address in [
            "https://user:password@example.com",
            "file:///tmp/key",
            "https://example.com?key=secret",
            "https://example.com/#anchor",
        ] {
            assert!(normalize_base_url(address).is_err());
        }
    }

    #[derive(Default)]
    struct MemoryCredentials(Mutex<HashMap<String, String>>);

    impl GatewayCredentials for MemoryCredentials {
        fn read(&self, account: &str) -> Result<Option<String>, ()> {
            Ok(self.0.lock().unwrap().get(account).cloned())
        }
        fn write(&self, account: &str, key: &str) -> Result<(), ()> {
            self.0
                .lock()
                .unwrap()
                .insert(account.to_string(), key.to_string());
            Ok(())
        }
        fn delete(&self, account: &str) -> Result<(), ()> {
            self.0.lock().unwrap().remove(account);
            Ok(())
        }
    }

    fn store() -> GatewayStore {
        static NEXT_ID: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let unique = NEXT_ID.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let path = std::env::temp_dir().join(format!(
            "wordglance-gateway-{}-{unique}/gateways.json",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(path.parent().unwrap());
        GatewayStore::with_credentials(path, Box::new(MemoryCredentials::default()))
    }

    fn configured() -> GatewayConfig {
        serde_json::from_value(serde_json::json!({
            "connections": [
                {"id": "main", "name": "主网关", "base_url": "https://primary.example/proxy"},
                {"id": "backup", "name": "备用网关", "base_url": "https://backup.example/v1"}
            ],
            "chat_primary": {"connection_id": "main", "model": "chat-model"},
            "chat_backup": {"connection_id": "backup", "model": "backup-model"},
            "search_primary": {"connection_id": "main", "model": "search-model"},
            "search_backup": null,
            "mode": "translate"
        }))
        .unwrap()
    }

    #[test]
    fn gateway_config_keeps_routes_credentials_and_preferred_mode_independent() {
        let store = store();
        assert!(store.config().unwrap().connections.is_empty());
        store.save(configured()).unwrap();
        store.set_key("main", "fixture-primary-key").unwrap();
        store.set_preferred_mode(Mode::Explain).unwrap();
        let saved = store.save(configured()).unwrap();
        assert_eq!(saved.mode, Mode::Explain);
        assert!(saved.connections[0].has_key);
        assert!(!saved.connections[1].has_key);
        let chat = store
            .resolve_route(saved.chat_primary.as_ref().unwrap())
            .unwrap();
        let search = store
            .resolve_route(saved.search_primary.as_ref().unwrap())
            .unwrap();
        assert_eq!(chat.api_key, "fixture-primary-key");
        assert_eq!(search.api_key, "fixture-primary-key");
        assert_eq!(
            search.endpoint("search/messages").unwrap(),
            "https://primary.example/proxy/v1/search/messages"
        );
        assert!(store
            .resolve_route(saved.chat_backup.as_ref().unwrap())
            .is_err());
        let response = serde_json::to_string(&saved).unwrap();
        let disk = fs::read_to_string(&store.path).unwrap();
        assert!(!response.contains("fixture-primary-key"));
        assert!(!disk.contains("fixture-primary-key"));
        let reloaded = GatewayStore::with_credentials(
            store.path.clone(),
            Box::new(MemoryCredentials::default()),
        );
        assert_eq!(reloaded.config().unwrap().mode, Mode::Explain);
        assert_eq!(
            reloaded.config().unwrap().chat_primary.unwrap().model,
            "chat-model"
        );
        fs::remove_dir_all(store.path.parent().unwrap()).unwrap();
    }

    #[test]
    fn gateway_models_keep_capability_unknown_and_use_the_selected_connections_key() {
        use std::io::{Read, Write};
        use std::net::TcpListener;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}/custom", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            socket
                .set_read_timeout(Some(std::time::Duration::from_secs(5)))
                .unwrap();
            let mut request = Vec::new();
            let mut buffer = [0u8; 1024];
            while !request.windows(4).any(|part| part == b"\r\n\r\n") {
                let read = socket.read(&mut buffer).unwrap();
                assert!(read > 0);
                request.extend_from_slice(&buffer[..read]);
            }
            let request = String::from_utf8(request).unwrap().to_lowercase();
            assert!(request.starts_with("get /custom/v1/models http/1.1"));
            assert!(request.contains("authorization: bearer fixture-primary-key"));
            assert!(!request.contains("fixture-backup-key"));
            let body = r#"{"data":[{"id":"deepseek","name":"DeepSeek","supports_tool_call":true},{"id":"unknown"},{"id":"no-tools","supports_tool_call":false},{"id":"deepseek"}]}"#;
            write!(socket, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", body.len(), body).unwrap();
        });
        let store = store();
        let mut config = configured();
        config.connections[0].base_url = address;
        store.save(config).unwrap();
        store.set_key("main", "fixture-primary-key").unwrap();
        store.set_key("backup", "fixture-backup-key").unwrap();
        let models = tauri::async_runtime::block_on(store.fetch_models("main")).unwrap();
        assert_eq!(models.len(), 3);
        assert_eq!(models[0].id, "deepseek");
        assert_eq!(models[0].name, "DeepSeek");
        assert_eq!(models[0].supports_tool_call, Some(true));
        assert_eq!(models[1].supports_tool_call, None);
        assert_eq!(models[2].supports_tool_call, Some(false));
        server.join().unwrap();
        fs::remove_dir_all(store.path.parent().unwrap()).unwrap();
    }

    #[test]
    fn malformed_addresses_cannot_be_silently_rewritten_before_sending_credentials() {
        assert!(normalize_base_url("https://example.com/\nproxy").is_err());
        assert!(normalize_base_url("https://example.com\\other").is_err());
    }

    #[test]
    fn replacing_a_connection_address_clears_its_key_without_touching_other_connections() {
        let store = store();
        store.save(configured()).unwrap();
        store.set_key("main", "fixture-primary-key").unwrap();
        store.set_key("backup", "fixture-backup-key").unwrap();
        let mut updated = configured();
        updated.connections[0].base_url = "https://different.example".into();
        let saved = store.save(updated).unwrap();
        assert!(!saved.connections[0].has_key);
        assert!(saved.connections[1].has_key);
        assert!(store
            .resolve_route(saved.chat_primary.as_ref().unwrap())
            .is_err());
        store.clear_key("backup").unwrap();
        assert!(!store.config().unwrap().connections[1].has_key);
        let mut invalid = saved;
        invalid.chat_primary.as_mut().unwrap().connection_id = "missing".into();
        assert!(store.save(invalid).is_err());
        assert_eq!(
            store.config().unwrap().chat_primary.unwrap().connection_id,
            "main"
        );
        fs::remove_dir_all(store.path.parent().unwrap()).unwrap();
    }

    #[test]
    fn model_catalog_never_returns_a_key_echoed_by_the_gateway() {
        use std::io::{Read, Write};
        use std::net::TcpListener;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            let mut request = [0u8; 4096];
            socket.read(&mut request).unwrap();
            let body = r#"{"data":[{"id":"fixture-primary-key"},{"id":"valid","name":"echo: fixture-primary-key"}]}"#;
            write!(
                socket,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            )
            .unwrap();
        });
        let store = store();
        let mut config = configured();
        config.connections[0].base_url = address;
        store.save(config).unwrap();
        store.set_key("main", "fixture-primary-key").unwrap();
        let models = tauri::async_runtime::block_on(store.fetch_models("main")).unwrap();
        assert!(!serde_json::to_string(&models)
            .unwrap()
            .contains("fixture-primary-key"));
        assert_eq!(models.len(), 1);
        assert_eq!(models[0].name, "valid");
        server.join().unwrap();
        fs::remove_dir_all(store.path.parent().unwrap()).unwrap();
    }

    #[test]
    fn model_catalog_stops_at_redirects_and_reports_authentication_without_the_response_body() {
        use std::io::{Read, Write};
        use std::net::TcpListener;
        for (status, expected) in [("302 Found", "重定向"), ("401 Unauthorized", "认证失败")]
        {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let address = format!("http://{}", listener.local_addr().unwrap());
            let server = std::thread::spawn(move || {
                let (mut socket, _) = listener.accept().unwrap();
                let mut request = [0u8; 4096];
                socket.read(&mut request).unwrap();
                let body = "fixture-primary-key";
                write!(socket, "HTTP/1.1 {status}\r\nLocation: http://127.0.0.1:1/leak\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", body.len(), body).unwrap();
            });
            let store = store();
            let mut config = configured();
            config.connections[0].base_url = address;
            store.save(config).unwrap();
            store.set_key("main", "fixture-primary-key").unwrap();
            let error = tauri::async_runtime::block_on(store.fetch_models("main"))
                .err()
                .unwrap();
            assert!(error.contains(expected));
            assert!(!error.contains("fixture-primary-key"));
            server.join().unwrap();
            fs::remove_dir_all(store.path.parent().unwrap()).unwrap();
        }
    }
}
