# 名词解释实施记录

集成分支：`feature/term-explanation`，应用基线：`dd97795`。实现已完成，见 [PR #5](https://github.com/bestkojima/rust-translator/pull/5)，通过 PR 关联关闭父问题和各实施票；未自动合并 main。完整范围见 [设计规格](term-explanation-design.md) 与 [公共契约](term-explanation-contract.md)。

## 任务图

| 问题 | 交付 | 阻塞 |
|---|---|---|
| [#2](https://github.com/bestkojima/rust-translator/issues/2) | 可配置网关、主备路由、凭据与模型列表的完整设置链路 | 无 |
| [#3](https://github.com/bestkojima/rust-translator/issues/3) | DeepSeek 流式解释、工具循环、搜索来源、两路备用和取消 | #2 |
| [#4](https://github.com/bestkojima/rust-translator/issues/4) | 浮窗 mode、追问会话、来源、状态与故障反馈 | #2；最终与 #3 集成 |
| [#6](https://github.com/bestkojima/rust-translator/issues/6) | 两轴审查的布局越界和可读性修复 | #2、#3、#4 |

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

## 最终证据与交付

- `f89b597` 代码候选：`npm test` 11/11；`cargo test --manifest-path src-tauri/Cargo.toml` 51/51；`npm run build` 通过。
- Windows MSVC + Tauri NSIS x64 打包通过，版本 0.2.0；安装包 `一划_0.2.0_x64-setup.exe`。本机使用既有共享编译缓存，未覆盖正在运行的旧版 executable。
- 本地 HTTP fixtures 覆盖分片工具参数、搜索 Messages 格式、来源匹配、独立备用、材料复用、取消、查询预算、正文上限、凭据不回显及过期窗口。浏览器 fixtures 覆盖实际页面交互与渲染；图片保存在 `docs/explanation-window.png`、`docs/translation-window.png`、`docs/gateway-settings.png`。
- 两轴原候选各 1 项发现，均已修复，完整来源和修复证据见 [审查记录](term-explanation-review.md)。
- 未调用用户服务器、未使用真实 Key、未用 CUA。安装和原生 Windows/真实云端联测仍待用户执行：先从托盘退出旧版，安装新版，在模型接口的自定义网关页配置地址及 Key，再选聊天和搜索主用/备用路由。
