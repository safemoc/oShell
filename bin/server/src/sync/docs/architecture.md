# 服务端同步模块代码架构

oShell Server 为单人自托管客户端提供云同步 API，没有网页、账户或设备注册。客户端主动访问服务端。桌面端本地数据仍在 SQLite，同步只传客户端加密后的快照，不传整个数据库。服务器不能解析、检索或合并上传内容。

- `main.rs`：服务启动和交互式 `provision` 命令。
- `sync/mod.rs`：ENV、HTTPS 反代边界和 JSON API。
- `sync/auth.rs`：OPAQUE 口令验证、IP 限流及短时访问凭证。
- `sync/store.rs`：SQLite 单行快照，含单调递增版本。条件写入的读取与更新在同一写事务。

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
| `OSHELL_SYNC_TOKEN_TTL_SECS` | `60`；允许 5–300 秒 |

HTTP 直连时不设置 `OSHELL_SYNC_TRUST_PROXY`，直接用对端 IP 限流。HTTP 的短期令牌可被窃听，仅在可信网络或加密隧道内使用。公网部署建议用 HTTPS 反向代理。下面是 Nginx HTTPS 虚拟主机里的路由示例（另行配置有效证书和域名；不可照搬到明文虚拟主机）。同主机配置 `OSHELL_SYNC_TRUST_PROXY=127.0.0.1`。不要把服务端 loopback 接口转发为公网明文，也不要在同主机允许不可信进程直接接触这个代理信任边界。本示例以 Nginx 为唯一入口；若前面还有可信负载均衡，在 Nginx 精确配置可信代理和真实地址，不能转发客户端自报的头部。

```nginx
location /v1/ {
    client_max_body_size 6m;
    proxy_pass http://127.0.0.1:9797;
    proxy_set_header X-oShell-Client-IP $remote_addr;
}
```

不要启用记录请求正文、认证头或响应正文的代理调试日志。限流、临时挑战和短期凭证均为进程内状态；单实例运行，重启会清除这些状态、立即失效此前凭证，不清除 SQLite 快照。后续如需多实例，应先引入共享限流/挑战状态，不能仅复制进程。重新生成 ENV 不等于安全轮换：客户端依 OPAQUE export key 加密的旧快照必须在旧凭据尚可使用时备份或通过客户端迁移，不能直接替换配置后指望解密。

## 协议 v1

所有二进制字段都使用 Base64URL，无 padding。所有响应均 `Cache-Control: no-store`。

OPAQUE 使用 `opaque-ke` 4.0.1，Ristretto255 OPRF，TripleDh Ristretto255/SHA512，Argon2 默认 KSF；注册和登录使用默认标识、上下文和参数，服务器的 credential identifier 为 ASCII `oshell-cloud-sync-v1`。不要把密码或者 OPAQUE 的 session/export key 放入 JSON。

1. `POST /v1/auth/start`，JSON `{"request":"..."}`，字段是 OPAQUE CredentialRequest。响应 `{"id":"...","response":"..."}`，response 为 CredentialResponse，id 为临时挑战 ID。
2. 客户端完成 OPAQUE 计算，无效口令会在本地失败。成功则 `POST /v1/auth/finish`，JSON `{"id":"...","request":"..."}`，request 为 CredentialFinalization。响应 `{"token":"..."}`。挑战单次使用，同一 IP 有效。丢弃挑战或证明不正确均占据尝试次数；成功才取消该挑战的失败计数。默认滚动 3 分钟内第 11 次尝试触发 30 分钟封禁。封禁回 `429`，并带 `Retry-After` 秒值。
3. `GET /v1/snapshot`，`Authorization: Bearer <token>`，返回 `{"revision":0,"ciphertext":null}` 或已有版本和密文。服务端没有永久会话；短时签名凭证默认 60 秒、绑定来源 IP。
4. `PUT /v1/snapshot`，同一认证头，JSON `{"revision":0,"ciphertext":"..."}`。revision 必须是当前已知版本，所写密文最长 4 MiB（Base64 前）。成功返回新 `{"revision":1}`。过期版本返回 `409` 与 `{"error":"revision_conflict","revision":当前版本}`，不写任何数据。客户端不能把冲突当成自动覆盖的许可，应该重新拉取并在本地处理。
5. 密文由客户端制定封装及加解密规则，包括密钥派生、随机数和认证标签。服务端只校验大小、编码和版本；错误响应既不返回同步口令，也不返回密码学内部异常。
