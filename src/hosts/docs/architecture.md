# 主机库代码架构

`desktop` 将主机库设为启动页，继续管理终端标签。`hosts` 管理页面交互和编辑草稿，`model.rs` 校验输入并解析 SSH 命令，`store.rs` 负责 SQLite，`view.rs` 绘制主机库和表单。`desktop/terminal.rs` 复用 OpenSSH 和现有 PTY，连接结果写回 SQLite。

```mermaid
flowchart TB
    UI["主机库与编辑表单"] --> State["主机库状态"]
    State --> Validate["输入校验"]
    State --> Database["SQLite"]
    UI --> Session["OpenSSH 会话"]
    Session --> State
```

主机可属于一个分组并带多个标签。分组和标签可独立创建。主机及关联标签在同一个事务提交。上次连接状态只在用户发起 SSH 连接后更新。认证成功即在线，认证前连接退出即离线，手动关闭未完成的标签保留已有状态。修改连接参数后清除旧配置的结果。保存连接结果时校验尝试编号，避免旧结果覆盖新的尝试。

计划在总览和标签视图将筛选后的主机按分组分段，分组视图继续使用单组卡片网格。
