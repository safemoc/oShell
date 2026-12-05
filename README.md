# oShell

oShell 是一个本地优先的个人 SSH 桌面工具，目标平台是 Windows、macOS 和 Debian / Ubuntu。项目使用 Rust、Iced 和 `iced_term`。启动后进入主机库。SSH 会话和本地 Shell 各自使用独立标签。

## 运行

使用稳定版 Rust 和 Cargo，在图形桌面下运行。

```sh
cargo run --locked
```

- 点击 **新增主机**，填写 SSH 地址和端口。也可以粘贴 SSH 命令后点击 **填充**，再设置分组、标签和认证方式。
- 点击主机卡片上的 **连接** 使用系统 OpenSSH 登录。**在线**表示上次 SSH 认证成功，**离线**表示上次连接失败，尚无结果时显示**未连接**。
- 点击左侧终端图标打开本地 Shell，点击标签切换，点击 `×` 或执行 `exit` 关闭。会话中的 **监控** 可以开关对应面板。
- 点击左下角齿轮打开 **设置**。七个分类可以切换，基础设置的各个入口可以搜索和打开。具体选项待接入。

主机、分组、标签和上次连接结果保存在本地 `hosts.sqlite3`。使用 SSH 连接时，系统需要提供 `ssh` 命令。选择密码认证时，可以在新增或编辑主机的表单填写密码。密码写入系统凭据库，SQLite 只记录引用。未填写时，在连接弹窗中输入。首次连接未知主机时，核对弹窗中的 SHA256 指纹并选择信任。私钥文件方式保存本地路径。

## 打包

在对应系统安装 `cargo-packager` 并构建发布版。

```sh
cargo install cargo-packager --version 0.11.8 --locked
cargo build --release --locked
```

| 构建系统 | 打包命令 | 安装包 |
| --- | --- | --- |
| Windows | `cargo packager --release --formats nsis` | `.exe` |
| macOS | `cargo packager --release --formats dmg` | `.dmg` |
| Debian / Ubuntu | `cargo packager --release --formats deb` | `.deb` |

安装包输出到 `dist/`。已在 Ubuntu 24.04 x86_64 生成 `.deb` 并启动包内程序。面向多个 Debian / Ubuntu 版本发布时，在计划支持的最早版本上构建和验证 Linux 包。

## 开发文档

[主机库模块文档](src/hosts/docs/)和[设置模块文档](src/settings/docs/)分别记录对应功能。

- [代码架构](src/desktop/docs/architecture.md)
- [架构与技术选型](src/desktop/docs/decisions.md)
- [改动历史](src/desktop/docs/changes.md)
- [待办与已办](src/desktop/docs/tasks.md)
- [文字版测试案例](src/desktop/docs/test-cases.md)
