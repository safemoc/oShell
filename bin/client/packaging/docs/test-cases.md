# 客户端打包测试案例

- 在 Debian / Ubuntu 执行公共打包命令，使用 `dpkg-deb -I` 确认包名为 `o-shell` 且包含 `prerm`、`postinst`、`postrm`。重新封装失败时，保留原有 DEB，清理本次临时目录。
- 在 Windows PowerShell 和 macOS 终端执行同一条命令，分别检查 `dist/` 下的 NSIS `.exe` 和 `.dmg`。Windows 路径使用包含空格的项目目录。

- 在 Linux 用合成目录验证应用数据清理、拒绝符号链接及只匹配正式版凭据。Windows/macOS 原生安装、升级和重装待真机。

## 2026-12-16 设置与窗口收尾（e8019e9）

- 准备用默认及自定义 XDG 路径启用的自有启动项、Debug 启动项和一个同名但非 oShell 创建的测试条目。升级后原项保留；普通卸载后仅自有正式项移除。不要在现用用户目录做这项验收。
