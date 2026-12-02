# 名词解释与追问：需求对齐

状态：集成实现与审查修复完成，版本 0.2.0，见 PR #5。集成分支为 feature/term-explanation；原型仅作为设计参考，没有直接合并。真实网关与原生交互验证状态见实施记录。

## 交互原型

- 要验证的问题：名词解释、多轮追问与聊天/搜索双路备用，在切模式、半途失败、停止、换词及关闭时是否符合用户预期。
- 原型分支：[prototype/term-explanation](https://github.com/bestkojima/rust-translator/tree/prototype/term-explanation)，主源提交 `a464dee`；原型代码与截图仅保存在该独立分支。
- [实施问题与反馈入口](https://github.com/bestkojima/rust-translator/issues/1)已保存原型来源和待验证决策。
- 浏览器打开原型分支中的 `src/term-explanation.prototype.html` 即可运行。六个引导场景与自由操作均使用内存中的演示数据，不需要服务器、依赖或 Key。
- 原型不调用真实网关，不改变正在运行的一划；用户随后授权 implement-spec，正式代码按已确认规格独立实现，原型保留为来源。

## 已确认

- 继续使用一个划词图标。选中文字后点击图标，在同一浮窗内手动切换「翻译 / 名词解释」，不自动猜测用户意图。
- 名词解释首轮默认「一句定义 + 简短说明 + 一个例子」，使用搜索结果时展示可点击来源。
- 在名词解释中增加对话输入框，用于继续追问。
- 对话输入框位于同一浮窗底部；追问携带当前名词和已有对话上下文。重新划词开始新会话，首版不保存聊天历史。
- 名词解释模式默认固定浮窗，点击外部不关闭；用户仍可取消固定或主动关闭。普通翻译保留现有关闭行为。
- 搜索仅在名词解释模式启用，由模型按需使用；普通翻译保留现有流程。
- 用户通常使用反代 API，并希望利用搜索 tool。
- 用户提供的搜索网关通过 HTTP 执行检索；一划需要实现客户端函数 `web_search(query)`，调用搜索接口后，将结果交回聊天模型完成解释或追问。
- 用户当前网关的搜索和聊天共用调用 Key。新增配置允许聊天和搜索选择各自的主、备用接入点，每个接入点独立关联自己的 Key；不把主接口的 Key 自动发送到不同的备用服务器。客户端 Key 由用户在应用中填写，沿用本机凭据存储；不写入文档、源码或 Git。
- 首版仅接入搜索工具，不扩展网页正文抓取或 MCP。
- 解释模型选择 DeepSeek，继续通过用户的自定义反代网关调用，翻译模型的现有设置保持独立。根据用户给出的示例，初始模型 ID 候选为 `cn:deepseek-v4.1-flash`，具体可用性通过网关模型列表及后续实际调用确认；搜索请求的模型路由单独配置。
- 记住上次选择的模式，下次划词沿用。同一选区切换模式保留已有内容；重新划词开启新会话，主动关闭浮窗后清除会话。
- 搜索失败时优先使用用户配置的备用接口；没有备用接口或备用接口也不可用时直接报错。撤回此前「不联网继续」的提案，不在搜索失败后自动降级为无搜索解释。
- 聊天模型和搜索接口都提供备用配置，分别切换、互不牵连。聊天失败切换备用聊天模型；搜索失败切换备用搜索接口，不能将一种备用接入点当作另一种使用。

## 实施方案

- 聊天与搜索各为「一个主用 + 一个可选备用」，仅使用用户显式配置的接入点。不额外选择第三方服务，不循环重试。
- 有效请求遇到接口错误、连接失败或流式中断后，可切换本类已配置的备用；未配置备用或备用也失败时直接报错。无效本地输入直接提示，用户主动停止、换选区或关闭会话时取消整条工具链，不触发备用。
- 一轮回答内聊天最多从主用切到备用一次；备用承担该轮后续聊天，不反复切回主用。若主用已输出部分正文，备用基于当前名词、历史完整轮次和已获得的搜索材料重生成当前回答，以完整新回答替换未完成内容，避免把两个模型的半截回答拼接。
- 每次查询最多依次尝试主、备用两个搜索接口；返回空结果作为有效搜索结果交给模型，不伪造来源。每轮回答（含追问）最多允许模型发起两次查询，因此搜索 HTTP 请求最多四次；已成功的检索不因聊天模型切换而自动重做。
- 界面显示「搜索中」「已切换备用模型」「已切换备用搜索」等实际状态；最终失败保留清楚的失败原因与可辨识的部分内容，不冒充已完成解释。
- 网关接入点继续放在接入点列表的独立配置页，支持地址、模型列表/手动模型 ID 与凭据配置。备用搜索首版沿用本次已确认的 HTTP 搜索协议；其他搜索服务需要后续独立适配。
- 用户已授权开始正式实现。协议、测试边界及并行写入范围见 [实现契约](term-explanation-contract.md)。真实网关验证需要用户在应用内配置 Key，不读取或复用聊天中曾出现的密钥。

## 用户提供的搜索接口契约

服务基址由用户在本机设置。公开项目文档使用占位地址，不固化用户服务器 IP。

- `POST <网关地址>/v1/search/messages`，采用 Anthropic Messages 格式；不能将这个搜索请求发至 `/v1/chat/completions`。
- 认证使用 `Authorization: Bearer <Key>`，也接受 `x-api-key`。优先使用面板签发的客户端 Key。
- 请求包含 `model: "cn:deepseek-v4.1-flash"`、`max_tokens: 256`、`stream: false`、`tools: [{"type":"web_search_20250305","name":"web_search"}]`，查询放在最后一条 user 消息，至少两个字符。搜索模型 ID 与最终解释使用的聊天模型分别对待。
- 可用 `allowed_domains` / `blocked_domains` 限定来源；首版无需新增域名筛选界面。
- 返回最多五条搜索结果，`max_tokens` 不代表条数。按 content 块的 type 解析，不依赖数组下标：从 `server_tool_use.input.query` 获取查询，从 `web_search_tool_result.content[]` 获取 title/url，从文本块 citations 按 URL 匹配可选 cited_text 摘要。
- HTTP 200 允许空结果；400/401/429/503 应保留可理解的请求、认证、额度或上游失败信息，不无限重试。
- HTTP 搜索仅提供检索材料；聊天模型依然负责形成定义、说明、例子与后续回答。

协议依据：[WorkBuddy2API Panel v1.15.2 搜索接口文档](https://github.com/yreidev/workbuddy2api-panel/blob/v1.15.2/docs/api.md#联网搜索)。已核对作者同 tag 文档和相关源码；本次未调用用户网关或使用任何 Key。

## 网关能力核验与实现依赖

- 网关的 `/v1/chat/completions` 支持现代 `tools/tool_calls` 和流式 `delta.tool_calls`。应用需先拼接工具参数片段，再解析 JSON 并执行；首版不依赖旧式 functions/function_call 或严格 Schema。依据：[请求处理](https://github.com/yreidev/workbuddy2api-panel/blob/v1.15.2/internal/upstream/payload.go)、[SSE 实现](https://github.com/yreidev/workbuddy2api-panel/blob/v1.15.2/internal/upstream/sse.go)。
- `/v1/models` 可含 `supports_tool_call: true`，缺少字段不能直接判定模型不支持工具。网关公开源码的协议能力已确认，用户实际部署及所选 DeepSeek 模型能否稳定发起工具调用仍需实施阶段验证。依据：[模型列表实现](https://github.com/yreidev/workbuddy2api-panel/blob/v1.15.2/internal/server/handler.go)。
- 搜索使用非流式 JSON 提取 citations；作者实现的搜索 SSE 在完成后才写出，且不含同等 citations 信息。最终解释与追问仍使用聊天流式输出。依据：[搜索响应实现](https://github.com/yreidev/workbuddy2api-panel/blob/v1.15.2/internal/server/search_messages.go)。
- 搜索端点受上游能力限制，聊天模型 ID 不能无条件复用于搜索。依据：[搜索上游检查](https://github.com/yreidev/workbuddy2api-panel/blob/v1.15.2/internal/server/search.go)。
- 指定 v1.15.2 文档与已核对路由未证实存在 `/v1/fetch`；本轮不依赖该接口。

## 已核实的当前代码边界

- 现有浮窗、请求取消、请求隔离与首块立即显示/后续合批可复用。
- 当前服务商 endpoint 来自内置 providers.json，没有用户可配置的反代 base_url。
- 当前流式解析面向译文文本，不处理搜索工具和结构化来源。Chat Completions 的 tool_calls/function_call 会触发错误，Anthropic 的 tool_use 也未接入。
- 新功能不能仅靠改变提示词接通搜索。应依据实际反代协议增加支持，保留普通翻译的现有协议与行为。

## 协议术语

- 服务端内置搜索：服务商执行搜索，一划发送对应声明并接收正文、状态及来源。
- 客户端 function tool：模型返回工具名称和参数，一划执行工具，再把结果提交给模型。此路线需要工具执行循环。

官方资料：[Anthropic 工具说明](https://platform.claude.com/docs/en/agents-and-tools/tool-use/overview)、[OpenAI function calling](https://developers.openai.com/api/docs/guides/function-calling)、[OpenAI web search](https://developers.openai.com/api/docs/guides/tools-web-search)。用户反代的实际部署及模型能力仍需在实现阶段核验。
