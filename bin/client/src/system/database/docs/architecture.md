# 外部数据库连接代码架构

系统模块提供 Options、connect、Session 与 QueryResult。SQLite 连接由受 Mutex 保护的阻塞任务持有；PostgreSQL 和 MySQL 使用 Tokio 异步连接，同一会话串行处理。最多保留 500 行、128 列、每格 1 KiB、整批 2 MiB；超出上限标记截断。释放最后一个会话引用时断开连接。
