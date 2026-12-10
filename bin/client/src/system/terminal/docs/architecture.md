# 终端会话代码架构

为本地 Shell 和 SSH 进程创建 `iced_term` PTY，设置工作目录、环境变量和默认配色。

metrics.rs 采集系统指标并输出可缺失的统一样本。Linux 本机和远端使用相同只读脚本；macOS 和 Windows 本机使用系统自带命令。
