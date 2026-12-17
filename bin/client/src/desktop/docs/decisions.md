# 桌面模块架构设计与技术选型

项目方案来自 [Notion · oShell](https://app.notion.com/p/42d98cd93c8b811f89a6cd2184ceb271?pvs=204)。

| 层级           | 选型                                                   | 依据                                                                          |
|----------------|--------------------------------------------------------|-------------------------------------------------------------------------------|
| 项目与桌面界面 | Cargo、Rust、Iced 0.14                                 | 单个原生桌面程序覆盖 Windows、macOS 和 Linux。                                |
| 终端与 PTY     | `iced_term` 0.8、`alacritty_terminal` 0.25（传递依赖） | 两个库版本与 Iced 0.14 兼容，直接复用终端解析、滚动缓冲、颜色映射和系统 PTY。 |
| 窗口标题栏     | Iced 无装饰窗口与应用内标题栏                          | 最小化、最大化、关闭、拖动使用 Iced 窗口任务。                                |
| 首版 SSH       | 系统 OpenSSH、`ssh-agent`                              | 由 PTY 启动系统 `ssh`，沿用系统 SSH 配置和主机校验。                          |
| 数据与偏好     | 主机库使用 SQLite                                      | 主机、分组、标签和连接结果由 `hosts` 模块保存。界面偏好仍可后续用 JSON 保存。 |
| 打包           | cargo-packager                                         | Windows 用 NSIS `.exe`，macOS 用 `.dmg`，Debian / Ubuntu 用 `.deb`。          |

桌面应用在 `bin/client` 中构建，保留同一 Cargo 包内的桌面、主机库和设置模块。根 Cargo workspace 将桌面包设为默认成员，并包含独立构建的
`bin/server`。服务端包可单独构建，桌面图形依赖留在桌面包中。系统 OpenSSH 与本地 Shell 共用 PTY 和终端标签生命周期。

参考 [iced_term 依赖清单](https://docs.rs/crate/iced_term/0.8.0/source/Cargo.toml)、[cargo-packager 使用说明](https://docs.crabnebula.dev/packager/)。

SSH 主机校验继续由 OpenSSH 完成。应用使用 `StrictHostKeyChecking=ask` 让新指纹经用户选择，已知主机指纹变更保持拒绝。应用弹窗使用
askpass 通道，密码和指纹确认不经终端文本输入。

客户端按桌面层、业务层和系统层组织。桌面层负责窗口与导航，业务层负责交互和用例，系统层提供本地数据、系统凭据、OpenSSH 和
PTY。共用界面样式放在源码根目录，供桌面和业务页面调用。

## 字体配置

启动时读取本地 TOML 文件。文件缺失时写入以下默认配置，已有配置文件保留。配置无效时使用内置默认值。修改后重启生效。

```toml
[font]
family = "JetBrains Mono"
cjk_family = "Noto Sans CJK SC"
size = 13.0
line_height = 1.2
```

| 平台    | 配置文件                                                                         |
|---------|----------------------------------------------------------------------------------|
| Linux   | `$XDG_CONFIG_HOME/oShell/config.toml`，未设置时用 `~/.config/oShell/config.toml` |
| Windows | `%APPDATA%\oShell\config.toml`                                                   |
| macOS   | `~/Library/Application Support/oShell/config.toml`                               |

界面和终端共用字体配置。JetBrains Mono 用于英文和数字，Noto Sans CJK SC 用于中文，两套字体均编入客户端。启动时，
`desktop/fonts.rs` 将字体注册到 Iced 的共享渲染器，覆盖界面文字、输入框和终端输出。同名字体已在系统安装时，客户端仍使用内置版本。

已有配置缺少 `cjk_family` 或指定旧版的微软雅黑系列时，运行时使用 Noto Sans CJK SC。其它自定义字体继续从配置读取。自定义
`family` 时可填写系统已安装的等宽字体族名称，以便终端按等宽网格显示。

内置 Noto Sans CJK SC 采用官方 2.004 的简体中文可变
TTF，单文件包含多个字重。两套字体的版权与许可文件随安装包分发。[Noto Sans CJK 2.004](https://github.com/notofonts/noto-cjk/releases/tag/Sans2.004)

## 2026-12-16 设置与窗口收尾（e8019e9）

叉号按设置处理，托盘「退出」不再走叉号确认；只有保存成功才按确认结果收起或退出。托盘失联时恢复已隐藏窗口，避免没有入口可找回。Linux 静默启动只处理开机启动传入的标记，不改变普通手动打开。

## 自定义背景

缓存一次已解码的图片句柄，预览和桌面共用定位与绘制逻辑，逐帧不打开文件，也不改原默认光晕。

## 可配置快捷键

使用现有事件总线，不绑定系统级全局热键。已被系统或窗口管理器占用的组合可能无法由应用接收。

- 沿用一个刷新订阅，不给主机单独起计时器。
