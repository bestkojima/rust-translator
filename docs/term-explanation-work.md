# 名词解释实施记录

集成分支：`feature/term-explanation`，应用基线：`dd97795`。父问题：[一划 #1](https://github.com/bestkojima/rust-translator/issues/1)。完整范围见 [设计规格](term-explanation-design.md) 与 [公共契约](term-explanation-contract.md)。

## 任务图

| 问题 | 交付 | 阻塞 |
|---|---|---|
| [#2](https://github.com/bestkojima/rust-translator/issues/2) | 可配置网关、主备路由、凭据与模型列表的完整设置链路 | 无 |
| [#3](https://github.com/bestkojima/rust-translator/issues/3) | DeepSeek 流式解释、工具循环、搜索来源、两路备用和取消 | #2 |
| [#4](https://github.com/bestkojima/rust-translator/issues/4) | 浮窗 mode、追问会话、来源、状态与故障反馈 | #2；最终与 #3 集成 |

#2 合并后，#3 与 #4 可按冻结的公共契约并行。每票独立 worktree，merger 汇总到一个集成分支；原型分支不合并。

## 接受条件

- 旧翻译无需网关配置依然可用；图标、语言选择、固定和空闲释放机制不变。
- 同一接入点只存一把 Key；主、备用隔离凭据；不随重定向或 URL 用户信息泄露认证。
- 模型发起搜索时执行真实 HTTP 协议，成功材料交回模型，正文与来源均可显示；最多两次查询。
- 聊天和搜索分别切备用。聊天重生成不拼正文、不重查成功材料；没有备用或备用失败清楚报错。
- 追问带完整上下文；停止、切模式、换词、关窗后旧事件不串回；不持久化会话。
- 首块立即显示、合批与最终尾块完整；搜索与备用状态可见。
- 本地协议回归与构建通过；真实服务器认证和模型能力如未验证需明确交付，不伪称通过。

## 验证安排

只在已有 Rust/Tauri 后端调用边界、本地 HTTP fixture，以及 TS 会话边界覆盖新增回归。实现者小步 red→green，单文件检查；集成者在最终候选运行一次全套和 Windows 打包，做 Standards/Spec 两轴审查。按用户要求不使用 CUA，不终止或替换用户正在运行的进程。
