# 服务端同步模块代码架构

oShell Server 为单人自托管客户端提供云同步 API，没有网页、账户或设备注册。客户端主动访问服务端。桌面端本地数据仍在 SQLite，同步只传客户端加密后的快照，不传整个数据库。服务器不能解析、检索或合并上传内容。

- `main.rs`：服务启动和交互式 `provision` 命令。
- `sync/mod.rs`：ENV、HTTPS 反代边界和 JSON API。
- `sync/auth.rs`：OPAQUE 口令验证、IP 限流及短时会话与请求重放检查。
- `sync/store.rs`：SQLite 两个独立单行快照槽位（手动 `/v1/snapshot` 与自动 `/v1/auto-snapshot`），各自含单调递增版本。条件写入的读取与更新在同一写事务。

## 部署

构建：`cargo build --release -p oshell-server`。在服务机可信终端运行 `./oshell-server provision /path/outside/repository/oshell-sync.env`，按提示两次输入同步口令。它只在生成注册材料时使用原始口令，不显示输入，不写入原始口令，不覆盖现有文件。在 Unix 上新文件权限为 0600；在其他系统上使用只有服务账户可以访问的目录。请保护、备份 ENV 文件，不要提交到 Git、发送到日志或与同步盘混存。最低 6 个字符不是安全建议；实际使用长且随机的口令短语。

由 systemd `EnvironmentFile`、Docker `env_file` 或等效服务管理器注入下面这些环境变量。程序不会读取工作目录里的 ENV 文件，也不将其视为运行时可修改配置。不要将原始口令放入 ENV。

| 环境变量 | 默认 / 用途 |
|---|---|
| `OSHELL_SYNC_OPAQUE_SETUP` | 必填，由 provision 输出 |
| `OSHELL_SYNC_OPAQUE_RECORD` | 必填，由 provision 输出 |
| `OSHELL_SYNC_BIND` | `127.0.0.1:9797`；可显式指定网卡 IP 或 0.0.0.0 |
| `OSHELL_SYNC_DB` | `oshell-sync.sqlite3`；建议显式指定服务账户可写的私有持久目录 |
| `OSHELL_SYNC_TRUST_PROXY` | 默认空；仅当指定的 loopback 代理 IP 是直接连接方，才读取其覆盖写入的 `X-oShell-Client-IP`。 |
| `OSHELL_SYNC_ATTEMPT_WINDOW_SECS` | `180`；允许 10–3600 秒 |
| `OSHELL_SYNC_ATTEMPT_LIMIT` | `10`；允许 1–100 次 |
| `OSHELL_SYNC_IP_BAN_SECS` | `1800`；允许 1–86400 秒 |
| `OSHELL_SYNC_PROOF_TTL_SECS` | `60`；允许 5–300 秒 |
| `OSHELL_SYNC_SESSION_TTL_SECS` | `60`；允许 5–300 秒 |

HTTP 直连时不设置 `OSHELL_SYNC_TRUST_PROXY`，直接用对端 IP 限流。HTTP 不加密请求元数据，也不防止拦截或阻断；仅在可信网络或加密隧道内使用。公网部署建议用 HTTPS 反向代理。下面是 Nginx HTTPS 虚拟主机里的路由示例（另行配置有效证书和域名；不可照搬到明文虚拟主机）。同主机配置 `OSHELL_SYNC_TRUST_PROXY=127.0.0.1`。不要把服务端 loopback 接口转发为公网明文，也不要在同主机允许不可信进程直接接触这个代理信任边界。本示例以 Nginx 为唯一入口；若前面还有可信负载均衡，在 Nginx 精确配置可信代理和真实地址，不能转发客户端自报的头部。

```nginx
location /v1/ {
    client_max_body_size 6m;
    proxy_pass http://127.0.0.1:9797;
    proxy_set_header X-oShell-Client-IP $remote_addr;
}
```

不要启用记录请求正文、认证头或响应正文的代理调试日志。限流、临时挑战和短期会话均为进程内状态；单实例运行，重启会清除这些状态、立即失效此前会话，不清除 SQLite 快照。后续如需多实例，应先引入共享限流/挑战状态，不能仅复制进程。

## 同步协议

桌面端与服务端使用同一套会话认证，不支持 Bearer。二进制字段用无 padding 的 Base64URL，响应使用 `Cache-Control: no-store`。

1. `POST /v1/auth/start` 交换 OPAQUE CredentialRequest、挑战 ID 和 CredentialResponse。继续使用已有的 Ristretto255/TripleDh/SHA512/Argon2 注册材料，不发送原始短语。
2. `POST /v1/auth/finish` 发送挑战 ID 与 CredentialFinalization。挑战按来源 IP 校验、只消费一次。服务端返回握手完成的 HMAC，客户端校验后才判定成功。每个会话只在进程内保存，默认 60 秒。套用既有的失败计数、挑战超时及 429 限流规则。
3. `GET /v1/snapshot` 和 `PUT /v1/snapshot` 携带会话 ID、递增序号和 HMAC-SHA256。标记绑定会话 ID、序号、读写操作和准确的请求正文；服务端在接受请求前原子检查序号，不重复执行已接受的请求。已认证的响应绑定对应请求、HTTP 状态和完整响应正文。
4. `GET /v1/auto-snapshot` 和 `PUT /v1/auto-snapshot` 沿用相同会话认证与乐观版本规则，但使用独立表槽位，不能读取或覆盖 `/v1/snapshot`。
5. 快照保留原格式与 4 MiB 密文限制。旧版本写入返回经认证的 409，不覆盖。服务端只存密文和版本。HTTP 下可看见请求元数据，也可阻断流量；公开部署仍推荐使用 HTTPS 或加密隧道。
