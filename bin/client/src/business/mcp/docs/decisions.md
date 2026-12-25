# 本地 MCP 设计选择

- 仅回环 \`127.0.0.1\`，动态端口；每次启动重新生成访问令牌。拒绝浏览器 Origin 和非匹配 Host，并对请求体限长。
- 按 MCP [Streamable HTTP](https://modelcontextprotocol.io/specification/2025-11-25/basic/transports) 提供无状态 JSON 响应。支持 initialize、ping、tools/list、tools/call；不提供 SSE。
- 设置页的“复制连接配置”提供 URL 和 Authorization 请求头。客户端必须支持自定义 HTTP 头；仅交给信任的客户端。权限和主机名单在整个应用退出后不保留。
- 权限模型保持最小：只配置可访问主机集合，以及其中允许执行远程命令的主机子集。连接和远程命令均不再逐条确认；SSH 认证与指纹仍由用户确认。关闭主机访问或其路由配置变化会撤销对应授权并使排队请求失效。
- 读主机仅返回 ID 和显示名。远程命令、只读诊断复用对应主机已认证的 SSH 共享通道，不开放任意本地 Shell、秘密读取或终端注入；不再暴露命令库模板和文件上传，避免出现权限模型之外的隐式能力。
