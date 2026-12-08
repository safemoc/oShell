# oShell

oShell 是一个本地优先的运维工作空间，包含桌面端和可选部署的服务端。桌面端使用 Rust、Iced 和 `iced_term`，目标平台是 Windows、macOS 和 Debian / Ubuntu。启动后进入主机库。SSH 会话和本地 Shell 各自使用独立标签。

## 工作区结构

```text
bin/
  client/                  # 桌面二进制 oshell
    src/
      desktop/              # 窗口、导航、终端标签与 SSH
      hosts/                # 主机库、本地 SQLite 与凭据引用
      settings/             # 设置页
      mcp/                  # 本机 MCP 接入设计
  server/                   # 独立服务端二进制 oshell-server
    src/
      mcp/                  # 服务端 MCP 接入设计
      sync/                 # 接收变更、合并与增量拉取设计
```

桌面 MCP 面向本机客户端，后续可在离线时访问授权的本地资源。服务端 MCP 面向获授权的外部客户端，访问服务器上的工作空间资源。服务端同步和 MCP 分别提供接口。当前已建立两端的模块位置，MCP 和同步的功能实现待接入。

后续在 `bin/client/src/` 下按功能添加桌面模块。

| 模块 | 计划目录 |
| --- | --- |
| 文件管理、命令模板、笔记 | `files/`、`command_templates/`、`notes/` |
| SQL 管理、AI 助手、插件 | `sql/`、`ai/`、`plugins/` |
| 全局搜索、运行任务 | `search/`、`tasks/` |
| 同步客户端 | `sync/` |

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

在仓库根目录可以运行 `cargo build --locked -p oshell-server` 单独构建服务端骨架，或运行 `cargo test --locked --workspace` 检查整个工作区。服务端骨架启动时会提示功能待实现并退出。

## 打包

在对应系统的仓库根目录安装 `cargo-packager` 并构建桌面发布版。

```sh
cargo install cargo-packager --version 0.11.8 --locked
cargo build --release --locked -p oshell
```

| 构建系统 | 打包命令 | 安装包 |
| --- | --- | --- |
| Windows | `cargo packager --release --formats nsis` | `.exe` |
| macOS | `cargo packager --release --formats dmg` | `.dmg` |
| Debian / Ubuntu | `cargo packager --release --formats deb` | `.deb` |

安装包输出到 `dist/`。已在 Ubuntu 24.04 x86_64 生成 `.deb` 并启动包内程序。面向多个 Debian / Ubuntu 版本发布时，在计划支持的最早版本上构建和验证 Linux 包。

## 开发文档

- [桌面框架和终端](bin/client/src/desktop/docs/)
- [主机库](bin/client/src/hosts/docs/)
- [设置](bin/client/src/settings/docs/)
- [桌面 MCP](bin/client/src/mcp/docs/)
- [服务端 MCP](bin/server/src/mcp/docs/)
- [服务端同步](bin/server/src/sync/docs/)
