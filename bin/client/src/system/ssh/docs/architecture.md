# SSH 连接代码架构

调用系统 OpenSSH 并启动 PTY。`askpass.rs` 通过本机通道转发认证和指纹提示，同一可执行文件在辅助进程模式下入口为 `helper`。
