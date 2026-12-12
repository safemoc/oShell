# 客户端打包设计与选型

客户端已有 Rust 和 Cargo 工具链。公共打包入口采用 Rust，直接启动 Cargo 和各系统的打包命令，支持 PowerShell、CMD 和 macOS / Linux 终端。

沿用客户端现有的 `cargo-packager` 配置。dpkg 维护脚本只装入 DEB，由 dpkg 在安装和卸载期间运行。
