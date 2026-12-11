# 客户端系统层代码架构

客户端系统层提供应用存储、系统凭据、SSH 连接和终端会话。SSH 使用系统层的 PTY 和凭据接口，业务模块按需调用。

文件访问与传输在 `transfer` 预留入口，外部数据库连接在 `database` 预留入口。

统一的系统诊断日志由 [logging](../logging/docs/architecture.md) 提供。
