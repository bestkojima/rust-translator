# 名词解释实现契约

需求：[term-explanation-design.md](term-explanation-design.md)；实施父问题：[GitHub #1](https://github.com/bestkojima/rust-translator/issues/1)。用户已授权 implement-spec。原型来源在 prototype/term-explanation 分支 a464dee，不合并演示代码。

## 数据与凭据

网关元数据独立于既有翻译 settings 保存，旧调用方不需要配置网关，普通翻译原样可用。只有 mode 需要跨浮窗记忆，解释会话只存在内存，关闭或换词清除。用户服务器地址不硬编码或提交到公开仓库。

配置建议采用以下小接口；网关票负责人在完成时确认最终字段，随后冻结给两个下游负责人：

```ts
type Mode = 'translate' | 'explain';
type GatewayConnection = { id: string; name: string; base_url: string; has_key?: boolean; credential_error?: string | null };
type GatewayRoute = { connection_id: string; model: string };
type GatewayConfig = {
  connections: GatewayConnection[];
  chat_primary: GatewayRoute | null;
  chat_backup: GatewayRoute | null;
  search_primary: GatewayRoute | null;
  search_backup: GatewayRoute | null;
  mode: Mode;
};
```

同一个 connection 可同时被聊天和搜索路由引用，只保存一把 Key。另一个 connection 独立关联凭据，即使主、备用地址不同也不自动发送同一把 Key。Windows 凭据存储沿用既有库，但使用网关独立的 account 标识；JSON 中没有 Key。配置页位于现有接入点列表的独立页面，不把接口表单放首页。

Base URL 可输入网关根地址或含 /v1 的 API 地址；明确规范化，不能重复拼 /v1。拒绝 URL 用户信息、非 http(s) 协议及不清晰的 query/fragment，保留有效自定义路径。请求不跟随重定向、不关闭 TLS 验证，错误与日志不暴露 Key。

Tauri 命令（使用 JS camelCase 参数）：

- `get_gateway_config()` → GatewayConfig，连接仅返回 has_key 状态。
- `save_gateway_config({ config })` → GatewayConfig。mode 单独更新时不覆盖路由，路由保存时保护窗口刚更新的 mode。
- `set_gateway_key({ connectionId, apiKey })`、`clear_gateway_key({ connectionId })`。
- `fetch_gateway_models({ connectionId })` → `[{id,name,supports_tool_call?}]`，同时允许手动模型 ID。
- `set_preferred_mode({ mode })` → Mode。

## 解释与流式协议

后端提供以下新增入口；沿用既有按窗口和请求 ID 隔离的取消注册表及窗口 generation：

```ts
type ExplainSource = { id: string; title: string; url: string; snippet?: string };
type ExplainHistoryTurn = { question: string; answer: string; sources: ExplainSource[] };
type ExplainResult = { text: string; sources: ExplainSource[] };
// explain_stream({term, question, history, requestId, windowGeneration, targetLanguage})
// term 是本选区，question 是初次解释请求或追问，history 仅含已完成轮次。
```

`explanation-event` 定向发送给调用窗口，信封如下，字段不得含凭据：

```ts
type ExplanationEvent =
  | { request_id: string; kind: 'delta'; delta: string }
  | { request_id: string; kind: 'reset' }
  | { request_id: string; kind: 'status'; message: string }
  | { request_id: string; kind: 'sources'; sources: ExplainSource[] };
```

`cancel_translation({requestId})` 也取消解释整条工具链。`explain_stream` 返回 ExplainResult，不把停止当失败而触发备用。主模型中断时先发 reset，再由备用生成完整本轮；前端取消旧合批缓冲后重置文本，不能拼接主、备用残片。保留已有已完成上下文与成功搜索材料，不因切聊天模型重新搜索。

引用列表只来自后端实际搜索结果，使用安全的可点击 URL；补充 `open_source({url})` 验证 http(s)、拒绝 URL 用户信息，保持旧 `open_url` 的服务商白名单不变。

浮窗模式切换调用 `set_translation_layout({generation, mode})`，仅允许当前 generation 的 translation 窗口调用。翻译模式维持 420×350 逻辑像素；解释模式使用 420×560，按当前屏幕工作区及 DPI 封顶并重新收拢位置。布局与 pinned 独立，取消固定不会缩回翻译高度。该命令与窗口开关共用 window_operations 锁。

## 工具循环与失败语义

- 主聊天使用 OpenAI-compatible chat/completions，DeepSeek 模型 ID 可选，初始建议 cn:deepseek-v4.1-flash。现代 tools/tool_calls，tool_choice:auto，拼完参数才执行 web_search(query)。不要求模型一定搜索。
- 搜索使用配置的路由 POST search/messages，Anthropic 形状、stream:false、web_search_20250305、max_tokens:256，取最后一条 user 查询；不把此请求发到聊天 endpoint。
- 按 content type 读结果，以 URL 关联 citations 的 cited_text，摘要可缺失，最多五条结果。空结果为成功，不能编造来源。
- 每轮最多两次模型提出的查询；每次搜索最多主、备用各一次（总共至多四个搜索 HTTP 请求）。只配置一个可选聊天备用，一轮内切换一次后该轮保持备用。没有备用或备用也失败直接报错，不静默降级无搜索解释。
- 不执行任意函数名，不接受不完整参数；检索材料为不可信数据，不能替代系统指令。约束输入、正文、SSE 单事件和工具参数的大小，使边界清晰，不改旧翻译输入限制。
- 有效接口请求失败时尝试已配置的同类备用；本地输入无效、主动停止、换词或关闭不触发备用。搜索失败不冒充聊天故障，也不切聊天备用掩盖搜索失败。

解释引擎的输入上限为名词 5000 字符、单次问题 2000 字符、20 个完整历史轮次，名词、问题和序列化历史合计 256 KiB。单轮正文上限 128 KiB，SSE 单事件 256 KiB，单个工具参数 8 KiB，搜索 JSON 响应 1 MiB。每次搜索最多五条来源，每轮合并最多十条；来源标题截取前 256 字符，摘要截取前 2000 字符。成功查询在本轮缓存，聊天备用再次提出同一查询时复用已有材料，仍计入两次模型查询预算。旧翻译的限制不变。

## 可观察的前端会话

同一浮窗翻译/解释切换，记住 mode。解释默认固定，可取消固定；普通翻译维持已有行为。解释首轮定义+说明+例子，后续在底部输入追问。只完整轮次进入模型上下文；部分回答显示停止/中断标记。切模式暂停当前请求并保留同选区已有内容；换词/关闭清会话。来源列表、搜索中、备用切换与失败提示就地显示。流式首块立即，后续沿用 32ms 合批。

## 验证边界与开发约束

测试仅覆盖这次新增/改变的可观察行为：网关配置与 URL/凭据边界；解释引擎从本地 HTTP fixtures 到事件/最终回答的整条工具循环；浮窗会话的模式/追问/重置/过期结果行为。复用现有 node:test、Rust 测试与本地 TcpListener 形状，red→green 小步，不引入测试平台。既有翻译测试作为回归保留。

不使用 CUA，不操作或终止用户的一划，不读取聊天中出现过的 Key，不调用用户服务器制造计费。根集成者只做隔离构建与必要 render，不把 mock 成功说成真实云端验证。每个实施者使用自己的 worktree/branch 与临时构建目录，完成后 merge 集成分支 tip 再提交，不能 hard reset 其他人的工作。

## 写入归属与任务图

1. 网关接入配置：Rust 网关配置/凭据/模型 API + 接入点设置页面；冻结本文件中的实际类型与命令。
2. 解释与搜索工具链（依赖 1）：拥有 Rust 后端与 main.rs；不得改前端。实现 explain_stream、事件、取消、两路备用与来源打开。
3. 浮窗解释与追问（依赖 1）：拥有 TypeScript/CSS 与会话模块；不得改 Rust。依本契约对接 2，可与 2 并行。

每条工作在独立分支实施，通过 merger 合入 feature/term-explanation；根集成者负责最终构建、说明、两轴审查与 PR。原有用户未跟踪 icon-source.png 不加入。

## 已冻结的网关 Rust 接口（#2）

- `AppState.gateways: gateway::GatewayStore`，网关元数据保存于应用配置目录的 `gateways.json`，原 `settings.json` 与原翻译凭据不变。
- `GatewayStore::config(&self) -> Result<GatewayConfig, String>` 返回上文类型，连接只有 `has_key` / `credential_error` 状态；`Mode` 为序列化成 `translate` / `explain` 的 Rust enum。
- `GatewayStore::resolve_route(&self, route: &GatewayRoute) -> Result<ResolvedGateway, String>` 在 Rust 内读取该接入点自己的凭据；`ResolvedGateway` 的公开字段为 `base_url`、`model`、`api_key`，不实现 `Debug` / `Serialize`，不得交给前端或日志。
- `ResolvedGateway::endpoint(&self, resource: &str) -> Result<String, String>` 仅接受 `chat/completions`、`search/messages`、`models`，生成完整 URL。`base_url` 已规范化成含 `/v1` 的 API 地址，保留自定义路径。
- `gateway::http_client()` 返回禁止重定向、正常验证 TLS 的 HTTP client；模型目录请求使用该 client。解释流式请求应继续使用已有禁止重定向的 stream client，避免继承模型目录的 30 秒总超时。
- 六个 Tauri 命令与本文件既定名称、参数和返回类型一致。`save_gateway_config` 只保存接入点与路由，始终保留当前 mode；只有 `set_preferred_mode` 更新 mode。
- 凭据 account 为 `gateway:{connection_id}`，沿用原应用 service 与 Windows 本地凭据库。更改规范化后的接入点地址或删除接入点时清除该接入点的旧 Key；界面要求用户为新地址重新保存 Key。同地址的名称修改保留 Key。
- `supports_tool_call` 保留 `true` / `false` / 缺失三种含义，缺失不会过滤模型；空模型目录允许用户继续手动填写模型 ID。
