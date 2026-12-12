# SQL 管理文字版测试案例

计划验收场景。选择测试数据源运行查询并查看结果表。

- 用三个独立测试库验证连接、只读查询、错误处理和断开。不得用生产库做验收。
- PostgreSQL 和 MySQL 表单校验端口和必填字段。关闭 TLS 只支持回环。
- 执行成功及失败均进入当前连接历史。重载历史不能执行；清空只影响此连接；重启仍保留。
- SQLite 使用已有文件；未知路径不能静默创建空文件。

Linux 可单独验证从连接表单保存到实际查询及重开后加载历史的完整状态流：

`root=$(mktemp -d /tmp/oshell-sql-test.XXXXXX); OSHELL_SQL_UI_TEST_ROOT="$root" XDG_DATA_HOME="$root/data" cargo test -p oshell-client create_connect_execute_and_reopen_history -- --ignored`

- 对照 SQL 两个新建入口的紧凑高度，并点击检查表单正常打开。
