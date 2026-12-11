# oShell

oShell 是一个本地优先的运维工作空间，包含桌面端和可选部署的服务端。桌面端使用 Rust、Iced 和 `iced_term`，目标平台是 Windows、macOS 和 Debian / Ubuntu。启动后进入主机库。SSH 会话和本地 Shell 各自使用独立 PTY。

## 工作区结构

```text
bin/
  client/                  # 桌面二进制 oshell-client
    src/
      main.rs              # 程序入口
      desktop/             # 窗口、导航和页面组装
      business/
        hosts/             # 主机库和连接请求
        terminal/          # 终端会话、交互和 SSH 认证弹窗
        settings/          # 设置页
        files/             # 文件管理入口
        command_templates/ # 命令模板入口
        notes/             # 笔记随记入口
        sql/               # SQL 管理入口
        ai/                # Anthropic 内置对话和设置
        mcp/               # 本机 MCP 界面、权限与请求
        plugins/           # 插件入口
        search/            # 全局搜索入口
        tasks/             # 运行任务入口
        sync/              # 自建云同步地址与验证入口
      system/
        storage/           # 应用数据目录、SQLite 和主机库持久化
        logging/           # 本地系统诊断日志
        credentials/       # 系统凭据库
        ssh/               # OpenSSH 和 askpass
        terminal/          # 本地 Shell 与 SSH 共用的 PTY
        transfer/          # 文件访问与传输入口
        database/          # 外部数据库连接入口
      style.rs             # 桌面层和各业务页面共用的样式
  server/                   # 独立服务端二进制 oshell-server
    src/
      sync/                 # 密文快照、短语验证和版本冲突检测
```

服务端可独立部署，只通过 HTTPS 反向代理对外开放。它验证口令短语并存取密文快照，不解密或合并数据。桌面端本版本只接入连接验证，真实数据的推送和恢复还未接入。

客户端的调用方向是桌面层 → 业务层 → 系统层。业务层通过系统层访问本地存储、凭据和连接。树中标注为「入口」的客户端目录已注册 Rust 模块，功能实现待接入。

## 运行

使用稳定版 Rust 和 Cargo，在图形桌面下运行。

```sh
cargo run --locked
```

- 点击 **新增主机**，填写 SSH 地址和端口。也可以粘贴 SSH 命令后点击 **填充**，再设置分组、标签和认证方式。
- 点击主机卡片上的 **连接** 使用系统 OpenSSH 登录。**在线**表示上次 SSH 认证成功，**离线**表示上次连接失败，尚无结果时显示**未连接**。
- 点击左侧终端图标回到已有会话；没有标签时自动打开本地 Shell。图标角标显示当前标签数量，零个时隐藏。要再开一条本地会话，点击终端标签栏的 `+`。终端页面顶部的标签可以切换会话，点击 `×` 或执行 `exit` 关闭；**监控** 打开右侧实时系统指标，包括 CPU、内存、系统盘和网络收发速率。Linux SSH 远端监控需客户端的 OpenSSH 支持会话复用。
- 点击左下角齿轮打开 **设置**。七个分类可以切换，基础设置的各个入口可以搜索和打开。云同步页可以保存 HTTPS 地址、输入短语并验证自建服务。短语不保留。

主机、分组、标签和上次连接结果保存在本地 `hosts.sqlite3`。使用 SSH 连接时，系统需要提供 `ssh` 命令。选择密码认证时，可以在新增或编辑主机的表单填写密码。密码写入系统凭据库，SQLite 只记录引用。未填写时，在连接弹窗中输入。首次连接未知主机时，核对弹窗中的 SHA256 指纹并选择信任。私钥文件方式保存本地路径。

在仓库根目录可运行 `cargo build --locked -p oshell-server` 构建服务端。首次启动前用 `oshell-server provision` 在可信终端生成 ENV 验证材料。详细配置见[服务端同步文档](bin/server/src/sync/docs/architecture.md)。运行 `cargo test --locked --workspace` 检查工作区。

## 桌面诊断日志

日志位于应用数据目录的 `oShell/logs/oshell.log`：Linux 使用 `$XDG_DATA_HOME`（默认 `~/.local/share`），macOS 使用 `~/Library/Application Support`，Windows 使用 `%LOCALAPPDATA%`。每个文件达到 5 MiB 后轮转，保留最近 3 个历史文件。用 `OSHELL_LOG_LEVEL` 设置 `debug`、`info`（默认）、`warn`、`error` 或 `off`，重启后生效。只记录固定的诊断事件，不包含主机地址、SQL、终端内容、对话或凭据。详见[系统日志文档](bin/client/src/system/logging/docs/architecture.md)。

## AI 对话与本地 MCP

- **AI 助手 → AI 选项**：保存 Anthropic API Key，并可更改模型 ID。Key 只写入系统凭据库。只有点击发送才将输入和当前对话必要的历史发给 Anthropic，不会读取主机库或运行命令。
- **AI 助手 → 本地 MCP**：展开右侧栏，开启服务，按需要勾选权限及主机。点击 **复制连接配置**，将地址和 Authorization 请求头填入支持 Streamable HTTP 的外部客户端。令牌等同于访问权限，只交给信任的客户端；每次开启服务时重新生成。
- 主机连接和只读诊断需在 oShell 对明确的目标逐条确认。诊断首版只提供磁盘空间、运行时长，复用已认证的 SSH 通道。MCP 不读取 SSH 凭证，也不接受任意命令。

## 打包

在对应系统的仓库根目录安装 `cargo-packager` 并构建桌面发布版。

```sh
cargo install cargo-packager --version 0.11.8 --locked
cargo build --release --locked -p oshell-client
```

| 构建系统 | 打包命令 | 安装包 |
| --- | --- | --- |
| Windows | `cargo packager --release --formats nsis` | `.exe` |
| macOS | `cargo packager --release --formats dmg` | `.dmg` |
| Debian / Ubuntu | `cargo packager --release --formats deb` | `.deb` |

安装包输出到 `dist/`。已在 Ubuntu 24.04 x86_64 生成 `.deb` 并启动包内程序。面向多个 Debian / Ubuntu 版本发布时，在计划支持的最早版本上构建和验证 Linux 包。

## 开发文档

- [桌面框架](bin/client/src/desktop/docs/)
- [客户端业务层](bin/client/src/business/docs/)
- [主机库](bin/client/src/business/hosts/docs/)
- [终端业务](bin/client/src/business/terminal/docs/)
- [设置](bin/client/src/business/settings/docs/)
- [客户端系统层](bin/client/src/system/docs/)
- [服务端同步](bin/server/src/sync/docs/)
