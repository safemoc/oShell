<div align="center">

<img src="./bin/client/assets/icons/128.png" width="96" height="96" alt="oShell 图标">

# oShell

**一处管理 SSH 主机、终端和远程文件。**

保存常用的连接，把本地 Shell 和远程会话开在同一个窗口。连上服务器后，可以边敲命令，边看机器的运行状态。

Windows · macOS · Debian / Ubuntu

[下载与安装](#下载与安装) · [第一次使用](#第一次使用) · [反馈问题](https://github.com/safemoc/oShell/issues)

</div>

---

## 日常可以用它做什么？

| 你想做的事 | 打开这里 |
| --- | --- |
| 把工作和个人服务器分开，快速找到常连的机器 | **主机库**：用分组、标签、收藏和最近使用来整理 SSH 连接。目标机器不能直连时，可以指定一台或多台跳板机。 |
| 一边看日志，一边处理另一台机器 | **终端**：在同一个窗口开多个本地和 SSH 标签页。需要排查卡顿时，展开右侧监控，查看 CPU、内存、磁盘、进程和网卡流量。 |
| 上传配置文件，或把远端日志拉回电脑 | **文件管理**：左边浏览本机，右边连接远程主机，通过 SFTP 上传和下载单个文件。遇到同名文件不会直接覆盖。 |
| 写命令时少查一次用法 | **命令库**：搜索 Docker、APT 等常用模板，填好参数再复制。用本地 Bash 5+ 时，试着输入 `docker image `（末尾留一个空格）；出现建议后按 ↓ 开始选择，再用 ↑ / ↓ 移动；Tab 只补全，不执行。 |
| 临时查个表，不想另外打开数据库客户端 | **SQL 管理**：支持 PostgreSQL、MySQL 和 SQLite，默认用只读连接，执行记录留在本机。 |

## 下载与安装

到 [GitHub Releases](https://github.com/safemoc/oShell/releases) 查看是否有适合你系统的桌面安装包。**如果没有看到对应的安装包，说明该平台暂时没有可从这里下载的版本。** 想自行构建，可以按文末的[源码打包步骤](#从源码打包)操作；源码压缩包不是安装包。

| 系统 | 安装包格式 |
| --- | --- |
| Windows | `.exe` |
| macOS | `.dmg` |
| Debian / Ubuntu | `.deb` |

在 Debian / Ubuntu 中，应用菜单显示 `oShell`，APT 包名为 `o-shell`。关闭所有 oShell 窗口后运行 `sudo apt remove o-shell`，会删除正式版的本地数据和钥匙串凭据。卸载提示钥匙串不可用时，请登录提示中的用户、解锁钥匙串，然后重试。

> 连接 SSH 需要系统提供 OpenSSH 客户端。监控项目会因系统和连接方式而异；Windows 远程 SFTP 使用独立 SSH 会话，尚未完成 Windows 真机验收。

## 第一次使用

1. **添加主机。** 打开 oShell，进入**主机库 → 新增主机**。你可以填地址、端口和用户名，也可以粘贴现有的 `ssh` 命令，点**填充**后核对信息。
2. **发起连接。** 在主机卡片上点**连接**。首次连接时，把提示里的主机指纹和你从可信渠道拿到的指纹核对一致，再选择信任。
3. **开始工作。** 连接后会打开一个终端标签。想看机器状态就点**监控**；想回本机执行命令，就点标签栏的 **+** 开一个本地终端。

在**设置 → 外观**可以调整深浅主题、强调色、字体、字号和行高。字体相关改动重启后生效。

## 数据放在哪里？

主机配置保存在本机，选择保存的 SSH 密码会放在操作系统的凭据库里。不配置同步服务也能使用 oShell。

默认情况下，`cargo run` 使用独立的开发数据。安装版和 `cargo run --release` 继续使用原有数据。首次以调试模式启动时，oShell 不会复制原有的主机、设置或凭据。

| Linux 默认路径 | 调试版 | 正式版 |
| --- | --- | --- |
| 主机库、SQL 工作区和日志 | `~/.local/share/oShell-dev/` | `~/.local/share/oShell/` |
| 外观设置和同步服务器地址 | `~/.config/oShell-dev/` | `~/.config/oShell/` |

自定义了 `XDG_DATA_HOME` 或 `XDG_CONFIG_HOME` 时，对应目录会跟随这些设置。各平台都按 Rust 的 `debug_assertions` 区分环境，保存的 SSH 密码和 AI API Key 也分开存放。手动选择的 SSH 私钥和外部数据库仍指向原文件或服务。

新版 Debian / Ubuntu 安装包会在卸载时清理正式版的主机库、SQL 数据、设置、日志、临时文件、SSH 凭据和 AI API Key。安装后启动的程序会登记自定义 XDG 数据路径。正常升级会保留数据。

如果你有自建服务器，可以在**设置 → 云同步**验证连接，手动加密备份主机库，并在另一台电脑上恢复。不会保存口令短语，也不会自动同步。

## 反馈问题

遇到问题，可以到 [GitHub Issues](https://github.com/safemoc/oShell/issues) 说明你的系统、oShell 版本、操作步骤和看到的提示。截图或日志发出前，记得遮掉主机地址和凭据。

## 从源码打包

在目标系统上安装 Rust（含 Cargo）和系统的 C/C++ 构建工具，然后在仓库页面选择 **Code → Download ZIP**，解压后在项目根目录打开终端。也可以用 Git 克隆整个仓库。

```sh
cargo build --release --locked -p oShell
```

编译完成后可直接运行 `target/release/oShell`，Windows 上是 `target/release/oShell.exe`。如果只在自己电脑上用，不需要再制作安装包。如果想生成安装包，先安装打包工具：

```sh
cargo install cargo-packager --locked
```

在要打包的系统上，从项目根目录执行同一条命令。Windows 可以直接使用 PowerShell 或 CMD。

```text
cargo run --locked -p oshell-packaging
```

该命令会编译 release 版，并在 `dist/` 中生成当前系统的安装包。Windows 生成 NSIS `.exe`，macOS 生成 `.dmg`，Debian / Ubuntu 使用 `dpkg-deb` 生成 `.deb`。源码构建不会自动发布到 GitHub Releases。

## 完整卸载

- **Debian / Ubuntu**：使用系统包管理器卸载正式安装包。升级时直接安装新包，不要先卸载。
- **Windows**：使用新版安装包安装后，可从「设置 → 应用 → 已安装的应用」卸载。正常卸载清理当前用户的 Release 配置、数据库、日志和凭据；同系列安装器的升级流程会保留数据。
- **macOS**：退出 oShell，然后在终端运行 `"/Applications/oShell.app/Contents/MacOS/oShell" --uninstall`。若安装在个人 Applications 目录，把开头改为 `~/Applications`（不要把 `~` 放进引号）。仅将应用拖到废纸篓不会清理数据或钥匙串。

完整卸载不会删除 Debug 数据或用户自选的外部私钥。Windows 和 macOS 的原生安装、升级及重装验证仍待完成。

## 在自己的服务器部署同步服务

> **当前能力：** 在「设置 → 云同步」手动备份和恢复主机、分组、标签和跳板关系。备份在客户端加密；恢复只新增，不覆盖已有主机。凭据、私钥路径、主机备注、笔记和其他设置不在快照中。

下面以启用了 systemd 的 Linux 服务器为例。将源码下载到服务器，在项目根目录构建，然后用运行服务的普通账号初始化：

```sh
cargo build --release --locked -p oshell-server
srv="$HOME/.local/share/oShell-server"
install -d -m 700 "$srv"
install -m 755 target/release/oshell-server "$srv/oshell-server"
"$srv/oshell-server" provision "$srv/sync.env"
mkdir -p "$HOME/.config/systemd/user"
```

`provision` 会请你输入两次自己选择的口令短语；至少 6 个字符，建议用更长的口令短语。它生成用于验证的配置，不写入口令原文，也不会覆盖已有文件。请私下保管配置和口令，别把 `sync.env` 提交到 Git。

将下列内容保存为 `~/.config/systemd/user/oshell-sync.service`（没有该目录可先创建）：

```ini
[Unit]
Description=oShell Sync

[Service]
WorkingDirectory=%h/.local/share/oShell-server
EnvironmentFile=%h/.local/share/oShell-server/sync.env
ExecStart=%h/.local/share/oShell-server/oshell-server
Restart=on-failure

[Install]
WantedBy=default.target
```

```sh
systemctl --user daemon-reload
systemctl --user enable --now oshell-sync
systemctl --user status oshell-sync
```

如果希望退出登录后仍继续运行，可请服务器管理员为运行账号启用 linger（`loginctl enable-linger 用户名`）。

默认监听 `127.0.0.1:9797`，快照保存在上述工作目录。升级时只替换可执行文件，保留 `sync.env` 和 SQLite 数据库，无需重新运行 `provision`。已有反向代理若仍使用旧端口，可在 `sync.env` 显式指定 `OSHELL_SYNC_BIND=127.0.0.1:8787`，或同步修改代理端口。

### HTTP 直连

在 `~/.local/share/oShell-server/sync.env` 中保留原来的两项 `OSHELL_SYNC_OPAQUE_*`，删除旧的 `OSHELL_SYNC_TRUST_PROXY`，设置一次监听地址。例如将下面的 IP 替换成服务器内网或 VPN 网卡的实际地址。

```ini
OSHELL_SYNC_BIND=192.168.1.10:9797
```

若需要监听所有 IPv4 网卡，可使用 `OSHELL_SYNC_BIND=0.0.0.0:9797`。请先用安全组和防火墙限制访问来源。快照在客户端加密，上传和下载均经过会话验证。HTTP 仍会暴露连接元数据、可能被阻断，请仅在可信内网、VPN 或 SSH 隧道中使用，避免公网明文直连。请使用同一份代码构建桌面端和同步服务端。

```sh
systemctl --user restart oshell-sync
systemctl --user status oshell-sync --no-pager
```

桌面端打开 **设置 → 云同步**，填写 `http://192.168.1.10:9797`（换成客户端能访问的服务器 IP，不要填 `0.0.0.0`），输入短语并点击 **验证连接**。服务端没有管理页面。

### 可选的 HTTPS 反向代理

保留默认的本机监听，在 `sync.env` 增加 `OSHELL_SYNC_TRUST_PROXY=127.0.0.1` 并重启服务。在同机 Nginx 的 HTTPS 站点中配置以下路由。

```nginx
location / {
    client_max_body_size 6m;
    proxy_pass http://127.0.0.1:9797;
    proxy_set_header X-OShell-Client-IP $remote_addr;
}
```

代理应覆盖这个客户端 IP 请求头，而不是沿用访客传来的值。配置好 HTTPS 后，在桌面端打开 **设置 → 云同步**，填入例如 `https://sync.example.com`，输入刚才设的短语，点**验证连接**。客户端不会保存短语，也不会因验证而覆盖本地数据。
