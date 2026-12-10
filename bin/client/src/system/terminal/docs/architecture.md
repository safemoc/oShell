# 终端会话代码架构

为本地 Shell 和 SSH 进程创建 `iced_term` PTY，设置工作目录、环境变量和默认配色。


`metrics.rs` 管理监控样本和后台命令生命周期；`metric_commands.rs` 根据目标系统执行独立只读命令并在 Rust 里解析输出。Linux 使用 `cat`、`df`、`getconf`；macOS 使用 `top`、`vm_stat`、`sysctl`、`df`、`netstat`；Windows 使用 PowerShell 单项查询。项目不再携带内嵌监控脚本。
