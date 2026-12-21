# AI 助手架构设计与技术选型

- 连接固定的官方 HTTPS [OpenAI Chat Completions API](https://platform.openai.com/docs/api-reference/chat)，认证使用 `Authorization: Bearer`；默认模型 `gpt-4o-mini`，可以在当前会话的 AI 选项里设置其他 OpenAI 模型 ID。
- 界面采用遮罩输入；API Key 保存在独立的 OS 钥匙串条目，只在请求时取出。不会保存到项目、配置文件或聊天内容中。
- 请求只含用户主动提交的文本、当前会话的有限历史及内置角色提示；最多 90 秒，不自动重试、不跟随重定向、仅直连官方端点。错误只显示本地归类信息，避免暴露服务端回显。
- 内置对话没有任何 oShell 工具权限，与外部 MCP 设置隔离。历史仅保留当前应用会话。
