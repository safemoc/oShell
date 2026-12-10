# 本地 MCP 设计选择

- 仅回环 \`127.0.0.1\`，动态端口；每次启动重新生成访问令牌。拒绝浏览器 Origin 和非匹配 Host，并对请求体限长。
- 按 MCP [Streamable HTTP](https://modelcontextprotocol.io/specification/2025-11-25/basic/transports) 提供无状态 JSON 响应。支持 initialize、ping、tools/list、tools/call；不提供 SSE。
- 设置页的“复制连接配置”提供 URL 和 Authorization 请求头。客户端必须支持自定义 HTTP 头；仅交给信任的客户端。权限和主机名单在整个应用退出后不保留。
- 读主机仅返回 ID 和显示名；读模板仅返回目录及内置命令正文。连接和诊断各有权限位与主机范围，并需要单次桌面确认。诊断只接受预定义的 \`disk\` / \`uptime\`；不开放任意命令、秘密读取或终端注入。
