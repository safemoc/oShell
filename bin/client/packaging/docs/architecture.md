# 客户端打包架构

`oshell-packaging` 从工作区构建 `oShell` 的 release 二进制。按当前系统调用 `cargo packager`，在 Windows 生成 NSIS 安装程序，在 macOS 生成 DMG，在 Debian / Ubuntu 生成 DEB。

DEB 先构建到 `dist/` 下的临时目录。打包程序装入 `debian/` 中的 dpkg 钩子并完成重新封装后，再将成品移入 `dist/`。
