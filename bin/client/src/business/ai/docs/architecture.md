# AI 助手代码架构

`Assistant` 持有当前应用会话中的聊天、草稿、待响应请求与提供商配置。`view.rs` 渲染 Iced 对话界面与 Anthropic 专用设置；`Assistant::update` 将用户主动发送的文本交给 `anthropic.rs`，并把响应归到原会话。

`anthropic.rs` 按 Anthropic Messages API 创建文本请求；密钥通过专用系统钥匙串条目读取，不进入 JSON、聊天、日志或 MCP。对话不读取主机、终端、命令库或文件。
