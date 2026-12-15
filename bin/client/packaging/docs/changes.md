# 客户端打包改动历史

- 2026-12-12 将 Debian 专用打包入口迁移到 `oshell-packaging`，由同一条 Cargo 命令生成当前系统的安装包。

- Windows 用项目自带 NSIS 模板区分普通卸载与安装器升级；macOS 用可执行文件自身的 --uninstall。Linux 未执行真实卸载。
