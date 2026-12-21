# 客户端系统层代码架构

客户端系统层提供应用存储、系统凭据、SSH 连接和终端会话。SSH 使用系统层的 PTY 和凭据接口，业务模块按需调用。

文件与 SFTP 由 `transfer` 提供；PostgreSQL、MySQL 和 SQLite 连接由 `database` 提供。

统一的系统诊断日志由 [logging](../logging/docs/architecture.md) 提供。

## 2026-12-16 设置与窗口收尾（e8019e9）

`autostart.rs` 管理 Linux 当前用户的 XDG 自启动项，调试版和正式版名称不同。静默启动只为登录启动项加入 `--autostart-silent`，由桌面最小化窗口。Debian 正式卸载通过其既有登记路径定位同一配置位置，清理属于 oShell 的正式版启动项。

自动同步由同步客户端使用独立系统凭据服务保存短语；正式版卸载清理该服务条目及 `sync-auto.toml`、`sync-auto-state.json`，不触碰手动同步配置和其它应用凭据。

## 自定义背景

`background.rs` 验证和解码 PNG、JPEG、WebP；文件选择和导入解码走阻塞工作任务而非 UI 线程。应用配置保存当前托管图片槽，Debug 和 Release 根目录独立。
