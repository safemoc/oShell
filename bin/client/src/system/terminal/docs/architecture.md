# 终端会话代码架构

为本地 Shell 和 SSH 进程创建 `iced_term` PTY，设置工作目录、环境变量和默认配色。

`vendor/iced_term` 的渲染使用与 PTY 一致的整数逻辑像素字格。双宽字符跨两列居中，附加在字格中的组合字符和基本字符一起渲染。绘制缓存使用终端内容区的局部坐标。

`metrics.rs` 管理监控样本和后台命令生命周期；`metric_commands.rs` 根据目标系统执行独立只读命令并在 Rust 里解析输出。Linux
使用 `cat`、`df`、`getconf`；macOS 使用 `top`、`vm_stat`、`sysctl`、`df`、`netstat`；Windows 使用 PowerShell 单项查询。项目不再携带内嵌监控脚本。

本地 Bash 启动时可读取应用专用临时启动文件。文件先加载用户已有 .bashrc，再增加带会话令牌的提示符开始／忙标记；应用退出或终端关闭时自动释放临时文件。
