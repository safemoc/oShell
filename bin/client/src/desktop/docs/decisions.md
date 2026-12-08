# 桌面模块架构设计与技术选型

项目方案来自 [Notion · oShell](https://app.notion.com/p/42d98cd93c8b811f89a6cd2184ceb271?pvs=204)。

| 层级 | 选型 | 依据 |
| --- | --- | --- |
| 项目与桌面界面 | Cargo、Rust、Iced 0.14 | 单个原生桌面程序覆盖 Windows、macOS 和 Linux。 |
| 终端与 PTY | `iced_term` 0.8、`alacritty_terminal` 0.25（传递依赖） | 两个库版本与 Iced 0.14 兼容，直接复用终端解析、滚动缓冲、颜色映射和系统 PTY。 |
| 窗口标题栏 | Iced 无装饰窗口与应用内标题栏 | 最小化、最大化、关闭、拖动使用 Iced 窗口任务。 |
| 首版 SSH | 系统 OpenSSH、`ssh-agent` | 由 PTY 启动系统 `ssh`，沿用系统 SSH 配置和主机校验。 |
| 数据与偏好 | 主机库使用 SQLite | 主机、分组、标签和连接结果由 `hosts` 模块保存。界面偏好仍可后续用 JSON 保存。 |
| 打包 | cargo-packager | Windows 用 NSIS `.exe`，macOS 用 `.dmg`，Debian / Ubuntu 用 `.deb`。 |

桌面应用在 `bin/client` 中构建，保留同一 Cargo 包内的桌面、主机库和设置模块。根 Cargo workspace 将桌面包设为默认成员，并包含独立构建的 `bin/server`。服务端包可单独构建，桌面图形依赖留在桌面包中。系统 OpenSSH 与本地 Shell 共用 PTY 和终端标签生命周期。

参考 [iced_term 依赖清单](https://docs.rs/crate/iced_term/0.8.0/source/Cargo.toml)、[cargo-packager 使用说明](https://docs.crabnebula.dev/packager/)。

SSH 主机校验继续由 OpenSSH 完成。应用使用 `StrictHostKeyChecking=ask` 让新指纹经用户选择，已知主机指纹变更保持拒绝。应用弹窗使用 askpass 通道，密码和指纹确认不经终端文本输入。

客户端按桌面层、业务层和系统层组织。桌面层负责窗口与导航，业务层负责交互和用例，系统层提供本地数据、系统凭据、OpenSSH 和 PTY。共用界面样式放在源码根目录，供桌面和业务页面调用。
