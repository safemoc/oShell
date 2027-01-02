use super::super::command_templates::Commands;
use crate::system::{ssh::HostSystem, terminal::CompletionShell};

const CMD: &[(&str, &str)] = &[
    ("dir", "列出目录文件"),
    ("cd", "切换目录"),
    ("cls", "清屏"),
    ("echo", "显示文本"),
    ("set", "查看和设置环境变量"),
    ("type", "查看文件内容"),
    ("where", "查找命令位置"),
    ("ver", "查看系统版本"),
    ("help", "查看命令帮助"),
    ("copy", "复制文件"),
    ("move", "移动文件"),
    ("mkdir", "创建目录"),
];
const POWERSHELL: &[(&str, &str)] = &[
    ("Get-ChildItem", "列出目录文件"),
    ("Get-Location", "查看当前目录"),
    ("Set-Location", "切换目录"),
    ("Get-Process", "查看进程"),
    ("Get-Service", "查看服务"),
    ("Get-Command", "查找命令"),
    ("Get-Content", "读取文件"),
    ("Get-Help", "查看帮助"),
    ("Clear-Host", "清屏"),
    ("Get-NetAdapter", "查看网络接口"),
    ("Get-CimInstance", "查询系统信息"),
    ("Get-PSDrive", "查看驱动器"),
];
const WINDOWS_EXE: &[(&str, &str)] = &[
    ("ipconfig", "查看网络配置"),
    ("tasklist", "查看进程"),
    ("systeminfo", "查看系统信息"),
    ("netstat", "查看网络连接"),
    ("ping", "测试网络连通性"),
    ("whoami", "查看当前账户"),
    ("sc.exe", "管理 Windows 服务"),
    ("wevtutil", "查询事件日志"),
];
pub(super) fn linux(system: HostSystem) -> bool {
    matches!(
        system,
        HostSystem::Linux
            | HostSystem::Ubuntu
            | HostSystem::Debian
            | HostSystem::Centos
            | HostSystem::Fedora
            | HostSystem::Rhel
            | HostSystem::Rocky
            | HostSystem::AlmaLinux
            | HostSystem::Arch
            | HostSystem::Alpine
            | HostSystem::OpenSuse
            | HostSystem::Kali
    )
}
fn apt_system(system: HostSystem) -> bool {
    matches!(
        system,
        HostSystem::Ubuntu | HostSystem::Debian | HostSystem::Kali
    )
}
use std::{
    collections::{BTreeSet, HashMap, VecDeque},
    env, fs,
};

const LIMIT: usize = 10;
const RECENT_MATCH_LIMIT: usize = 2;
const RECENT_LIMIT: usize = 24;
const HISTORY_LIMIT: usize = 64;
const HISTORY_MAX_LEN: usize = 256;
// Curated from https://docs.docker.com/reference/cli/docker/
const DOCKER: &[(&str, &str)] = &[
    ("image", "管理镜像"),
    ("run", "从镜像创建并启动容器"),
    ("container", "管理容器"),
    ("compose", "管理多容器应用"),
    ("build", "构建镜像"),
    ("ps", "列出容器"),
    ("logs", "查看容器日志"),
    ("exec", "在运行中的容器中启动命令"),
    ("network", "管理网络"),
    ("volume", "管理卷"),
    ("info", "查看 Docker 系统信息"),
    ("version", "查看版本"),
];
const IMAGE: &[(&str, &str)] = &[
    ("ls", "列出本地镜像"),
    ("rm", "删除指定镜像"),
    ("pull", "从仓库拉取镜像"),
    ("push", "将镜像推送到仓库"),
    ("inspect", "查看镜像详情"),
    ("tag", "为镜像添加标签"),
    ("history", "查看镜像层历史"),
    ("build", "从 Dockerfile 构建镜像"),
    ("save", "导出镜像归档"),
    ("load", "从归档载入镜像"),
];
const CONTAINER: &[(&str, &str)] = &[
    ("ls", "列出容器"),
    ("run", "创建并启动容器"),
    ("start", "启动已创建的容器"),
    ("stop", "停止正在运行的容器"),
    ("rm", "删除容器"),
    ("logs", "查看容器日志"),
    ("exec", "在运行中的容器中启动命令"),
    ("inspect", "查看容器详情"),
];
const COMPOSE: &[(&str, &str)] = &[
    ("up", "创建并启动服务"),
    ("down", "停止并移除项目容器和网络"),
    ("ps", "列出项目容器"),
    ("logs", "查看服务日志"),
    ("build", "构建服务镜像"),
    ("pull", "拉取服务镜像"),
    ("config", "检查和展开 Compose 配置"),
    ("exec", "在运行中的服务容器内启动命令"),
];
const NETWORK: &[(&str, &str)] = &[
    ("ls", "列出网络"),
    ("inspect", "查看网络详情"),
    ("create", "创建网络"),
    ("rm", "删除网络"),
];
const VOLUME: &[(&str, &str)] = &[
    ("ls", "列出卷"),
    ("inspect", "查看卷详情"),
    ("create", "创建卷"),
    ("rm", "删除卷"),
];

// Debian apt(8); descriptions indicate when an operation changes the system.
const APT: &[(&str, &str)] = &[
    ("search", "搜索软件包"),
    ("show", "查看软件包详情"),
    ("list", "列出软件包"),
    ("update", "刷新软件包索引，不升级"),
    ("install", "安装软件包或本地 .deb"),
    ("upgrade", "升级，不移除已安装的软件包"),
    ("remove", "卸载软件包，保留配置文件"),
    ("autoremove", "移除无用依赖，建议先模拟"),
    ("reinstall", "重新安装指定包"),
    ("full-upgrade", "完整升级，可能移除已安装的软件包"),
    ("purge", "卸载并清除配置"),
    ("clean", "清理下载缓存，不卸载软件包"),
];
const APT_LIST: &[(&str, &str)] = &[
    ("--installed", "仅列出已安装的软件包"),
    ("--upgradable", "仅列出可升级的软件包"),
    ("--all-versions", "列出软件包的所有可用版本"),
];
const APT_CACHE: &[(&str, &str)] = &[
    ("policy", "查看候选版本和来源"),
    ("depends", "查看软件包依赖"),
    ("rdepends", "查看反向依赖"),
    ("search", "在本机软件包缓存中搜索"),
    ("show", "查看软件包详情"),
];

pub(super) struct Suggestion {
    pub(super) command: String,
    pub(super) hint: String,
}

#[derive(Default)]
pub(super) struct Catalog {
    pub(super) executables: BTreeSet<String>,
    sessions: HashMap<u64, SessionHistory>,
}

#[derive(Default)]
struct SessionHistory {
    values: super::completion_values::Cache,
    recent: VecDeque<String>,
    // Only current-session verified commands. Never persisted, synced, or sent to a model.
    history: VecDeque<String>,
}

impl Catalog {
    pub(super) fn values(&mut self, session: u64) -> &mut super::completion_values::Cache {
        &mut self.sessions.entry(session).or_default().values
    }

    pub(super) fn close(&mut self, session: u64) {
        self.sessions.remove(&session);
    }

    pub(super) fn record(&mut self, session: u64, line: &str) {
        // Respect leading-space history suppression; never import shell history from disk.
        if line.is_empty()
            || line != line.trim()
            || line.len() > HISTORY_MAX_LEN
            || !line.bytes().all(|b| (b' '..=b'~').contains(&b))
        {
            return;
        }
        let state = self.sessions.entry(session).or_default();
        if safe_history_line(line) {
            state.history.retain(|item| item != line);
            state.history.push_front(line.to_owned());
            state.history.truncate(HISTORY_LIMIT);
        }
        // Retain only recognized command names/subcommands, never arguments.
        let mut words = line.split_ascii_whitespace();
        let Some(first) = words.next().filter(|name| valid_name(name)) else {
            return;
        };
        if !matches!(
            first,
            "docker"
                | "apt"
                | "apt-cache"
                | "sudo"
                | "cd"
                | "pwd"
                | "echo"
                | "printf"
                | "history"
                | "export"
                | "source"
        ) && !self.executables.contains(first)
        {
            return;
        }
        let mut key = first.to_owned();
        if first == "docker" {
            if let Some(second) = words
                .next()
                .filter(|name| DOCKER.iter().any(|(item, _)| item == name))
            {
                key.push(' ');
                key.push_str(second);
                if let Some(third) = words
                    .next()
                    .filter(|name| children(&key).iter().any(|(item, _)| item == name))
                {
                    key.push(' ');
                    key.push_str(third);
                }
            }
        } else if matches!(first, "apt" | "apt-cache" | "sudo") {
            let mut subcommand = words.next();
            if first == "sudo" && subcommand == Some("apt") {
                key.push_str(" apt");
                subcommand = words.next();
            }
            if let Some(name) =
                subcommand.filter(|word| children(&key).iter().any(|(name, _)| name == word))
            {
                key.push(' ');
                key.push_str(name);
            }
        }
        state.recent.retain(|item| item != &key);
        state.recent.push_front(key);
        state.recent.truncate(RECENT_LIMIT);
    }

    #[cfg(test)]
    pub(super) fn list(
        &self,
        session: u64,
        input: &str,
        library: &Commands,
        local: bool,
    ) -> Vec<Suggestion> {
        self.list_for(
            session,
            input,
            library,
            local,
            HostSystem::Ubuntu,
            CompletionShell::Bash,
        )
    }

    pub(super) fn list_for(
        &self,
        session: u64,
        input: &str,
        library: &Commands,
        local: bool,
        system: HostSystem,
        shell: CompletionShell,
    ) -> Vec<Suggestion> {
        let empty = SessionHistory::default();
        let state = self.sessions.get(&session).unwrap_or(&empty);
        let mut result = vec![];
        let mut seen = BTreeSet::new();
        let library_items = library.completions_for(input, system);
        let native_windows = shell.native_windows() && system == HostSystem::Windows;
        let static_limit = LIMIT.saturating_sub(library_items.len().min(2));
        let mut push = |mut command: String, hint: String, limit: usize| {
            if native_windows
                && command
                    .get(..input.len())
                    .is_some_and(|head| head.eq_ignore_ascii_case(input))
            {
                command.replace_range(..input.len(), input);
            }
            if result.len() < limit
                && command.starts_with(input)
                && command.len() > input.len()
                && seen.insert(command.trim_end().to_owned())
            {
                result.push(Suggestion { command, hint });
            }
        };
        // For cd, rank only verified directories, including history typed without a slash.
        let cd = shell == CompletionShell::Bash
            && linux(system)
            && super::completion_values::is_cd(input);
        if cd {
            let mut paths = Vec::new();
            state
                .values
                .suggest(input, |command, hint| paths.push((command, hint)));
            paths.sort_by_key(|(command, _)| {
                state
                    .history
                    .iter()
                    .position(|entry| {
                        entry.trim_end().trim_end_matches('/') == command.trim_end_matches('/')
                    })
                    .unwrap_or(usize::MAX)
            });
            for (command, hint) in paths {
                push(command, hint.into(), static_limit.min(5));
            }
        }
        // Match the actual prefix, newest first, at most two history suggestions.
        // The rest of the ten-slot budget remains available for other sources.
        let matches: Vec<_> = state
            .history
            .iter()
            .filter(|entry| !cd && entry.starts_with(input) && entry.len() > input.len())
            .take(RECENT_MATCH_LIMIT)
            .collect();
        let remaining_recent = RECENT_MATCH_LIMIT.saturating_sub(matches.len());
        for entry in matches {
            push(entry.clone(), "历史命令".into(), LIMIT);
        }
        // Any unused recent slots may show sanitized command paths, not raw arguments.
        if local {
            for entry in state
                .recent
                .iter()
                .filter(|entry| {
                    entry.strip_prefix(input).is_some_and(|suffix| {
                        if suffix.is_empty() {
                            return !entry.contains(' ');
                        }
                        !suffix.trim_start_matches(' ').contains(' ')
                    })
                })
                .take(remaining_recent)
            {
                push(format!("{entry} "), "最近使用".into(), static_limit);
            }
            if input.len() < "docker".len() && "docker".starts_with(input) {
                push(
                    "docker ".into(),
                    "Docker · 管理容器和镜像".into(),
                    static_limit,
                );
            }
            for (root, hint) in [
                ("apt", "APT · 管理 Debian / Ubuntu 软件包"),
                ("apt-cache", "APT · 查询软件包缓存"),
                ("sudo apt", "APT · 以管理员身份管理软件包"),
            ] {
                if apt_system(system)
                    && (root != "sudo apt" || input.starts_with("sudo a"))
                    && input.len() < root.len()
                    && root.starts_with(input)
                {
                    push(format!("{root} "), hint.into(), static_limit);
                }
            }
            for parent in [
                "sudo apt list",
                "apt list",
                "sudo apt",
                "apt-cache",
                "apt",
                "docker image",
                "docker container",
                "docker compose",
                "docker network",
                "docker volume",
                "docker",
            ] {
                if !parent.contains("apt") || apt_system(system) {
                    if input == parent
                        || input
                            .strip_prefix(parent)
                            .is_some_and(|s| s.starts_with(' ') && !s[1..].contains(' '))
                    {
                        for (name, hint) in children(parent) {
                            let path = format!("{parent} {name}");
                            push(format!("{path} "), (*hint).into(), static_limit);
                        }
                        break;
                    }
                }
            }
        }
        if !cd && shell == CompletionShell::Bash && linux(system) {
            state.values.suggest(input, |command, hint| {
                push(command, hint.into(), static_limit.min(5));
            });
        }
        if shell == CompletionShell::Bash && linux(system) {
            super::completion_options::suggest(input, |command, hint| {
                push(command, format!("命令库 · {hint}"), static_limit);
            });
        }
        if native_windows {
            let builtins = match shell {
                CompletionShell::Cmd => CMD,
                CompletionShell::PowerShell => POWERSHELL,
                _ => &[],
            };
            for &(command, hint) in builtins.iter().chain(WINDOWS_EXE.iter()) {
                push(format!("{command} "), hint.into(), static_limit);
            }
        }
        for (name, command) in library_items {
            push(command.into(), format!("命令库 · {name}"), LIMIT);
        }
        if local && !input.contains(' ') && native_windows {
            for name in self
                .executables
                .iter()
                .filter(|name| {
                    name.get(..input.len())
                        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(input))
                })
                .take(LIMIT)
            {
                push(format!("{name} "), "本机可执行命令".into(), LIMIT);
            }
        } else if local && !input.contains(' ') {
            for name in self
                .executables
                .range(input.to_owned()..)
                .take_while(|name| name.starts_with(input))
                .take(LIMIT)
            {
                push(format!("{name} "), "本机可执行命令".into(), LIMIT);
            }
        }
        result
    }
}

// Obvious credential-bearing commands are never surfaced as full history.
// A shell cannot identify every application-specific secret; the remaining
// suggestions stay local to the same open terminal session only.
fn safe_history_line(line: &str) -> bool {
    let lower = line.to_ascii_lowercase();
    if [
        "password",
        "passwd",
        "authorization",
        "bearer ",
        "token",
        "secret",
        "api-key",
        "api_key",
        "apikey",
        "private-key",
        "private_key",
        "begin private",
        "sshpass",
        "docker login",
        "-----begin",
    ]
    .iter()
    .any(|s| lower.contains(s))
    {
        return false;
    }
    let words = shell_words::split(line).unwrap_or_default();
    if words.is_empty()
        || words.iter().any(|w| {
            w.contains("://")
                && w.split_once("://").is_some_and(|(_, remainder)| {
                    remainder
                        .split('/')
                        .next()
                        .is_some_and(|authority| authority.contains('@'))
                })
        })
    {
        return false;
    }
    let first = words[0]
        .rsplit('/')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    if first.contains('=') || matches!(first.as_str(), "export" | "set" | "env") {
        return false;
    }
    if matches!(
        first.as_str(),
        "mysql" | "mariadb" | "redis-cli" | "curl" | "wget"
    ) && words.iter().skip(1).any(|w| {
        ["-p", "-a", "-u", "--user"]
            .iter()
            .any(|flag| w.starts_with(flag))
    }) {
        return false;
    }
    true
}

fn children(parent: &str) -> &'static [(&'static str, &'static str)] {
    match parent {
        "docker" => DOCKER,
        "docker image" => IMAGE,
        "docker container" => CONTAINER,
        "docker compose" => COMPOSE,
        "docker network" => NETWORK,
        "docker volume" => VOLUME,
        "apt" | "sudo apt" => APT,
        "apt list" | "sudo apt list" => APT_LIST,
        "apt-cache" => APT_CACHE,
        _ => &[],
    }
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 60
        && name.as_bytes()[0].is_ascii_alphanumeric()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'+'))
}

pub(super) fn executables() -> BTreeSet<String> {
    let Some(path) = env::var_os("PATH") else {
        return BTreeSet::new();
    };
    let mut names = BTreeSet::new();
    for directory in env::split_paths(&path).filter(|p| p.is_absolute()).take(64) {
        let Ok(entries) = fs::read_dir(directory) else {
            continue;
        };
        for entry in entries.filter_map(Result::ok).take(5000) {
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            if !valid_name(&name) || names.contains(&name) {
                continue;
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                if !fs::metadata(entry.path())
                    .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
                {
                    continue;
                }
            }
            #[cfg(windows)]
            if !entry
                .path()
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| {
                    matches!(
                        ext.to_ascii_lowercase().as_str(),
                        "exe" | "com" | "cmd" | "bat"
                    )
                })
            {
                continue;
            }
            #[cfg(not(unix))]
            if !entry.path().is_file() {
                continue;
            }
            names.insert(name);
        }
    }
    names
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn windows_candidates_follow_the_shell_and_do_not_show_linux_commands() {
        let catalog = Catalog::default();
        let library = Commands::default();
        let cmd = catalog.list_for(
            1,
            "DI",
            &library,
            true,
            HostSystem::Windows,
            CompletionShell::Cmd,
        );
        assert!(cmd.iter().any(|s| s.command == "DIr "));
        assert!(
            catalog
                .list_for(
                    1,
                    "ap",
                    &library,
                    true,
                    HostSystem::Windows,
                    CompletionShell::Cmd
                )
                .is_empty()
        );
        assert!(
            catalog
                .list_for(
                    1,
                    "Get-S",
                    &library,
                    true,
                    HostSystem::Windows,
                    CompletionShell::Cmd
                )
                .is_empty()
        );
        assert!(
            catalog
                .list_for(
                    1,
                    "get-s",
                    &library,
                    true,
                    HostSystem::Windows,
                    CompletionShell::PowerShell
                )
                .iter()
                .any(|s| s.command == "get-service ")
        );
        assert!(
            catalog
                .list_for(
                    1,
                    "systemi",
                    &library,
                    true,
                    HostSystem::Windows,
                    CompletionShell::Cmd
                )
                .iter()
                .any(|s| s.command.starts_with("systeminfo"))
        );
        assert!(
            catalog
                .list_for(
                    1,
                    "systemi",
                    &library,
                    false,
                    HostSystem::Ubuntu,
                    CompletionShell::Bash
                )
                .is_empty()
        );
        assert!(
            catalog
                .list_for(
                    1,
                    "ls -",
                    &library,
                    true,
                    HostSystem::Windows,
                    CompletionShell::PowerShell
                )
                .is_empty()
        );
    }

    #[test]
    fn two_recent_results_maximum_with_static_and_library_candidates() {
        let mut catalog = Catalog::default();
        for suffix in ["first", "second", "third", "fourth"] {
            catalog.record(1, &format!("docker logs {suffix}"));
        }
        let list = catalog.list(1, "docker ", &Commands::default(), true);
        assert_eq!(list[0].command, "docker logs fourth");
        assert_eq!(list[1].command, "docker logs third");
        assert_eq!(
            list.iter()
                .filter(|s| matches!(s.hint.as_str(), "历史命令" | "最近使用"))
                .count(),
            2
        );
        assert_eq!(list.len(), 10);
        assert!(list.iter().skip(2).any(|s| s.command == "docker image "));
        assert!(list.iter().all(|s| s.command.starts_with("docker ")));
        assert_eq!(
            list.iter()
                .map(|s| s.command.trim_end())
                .collect::<BTreeSet<_>>()
                .len(),
            list.len()
        );
        assert!(
            catalog
                .list(1, "apt", &Commands::default(), true)
                .iter()
                .all(|s| s.hint != "历史命令" && s.hint != "最近使用")
        );
    }

    #[test]
    fn history_is_session_scoped_bounded_and_excludes_credential_lines() {
        let mut catalog = Catalog::default();
        let library = Commands::default();
        catalog.record(1, "echo alpha");
        catalog.record(1, " echo private");
        catalog.record(
            1,
            "curl -H 'Authorization: Bearer private' https://example.test",
        );
        catalog.record(1, "export API_KEY=private");
        catalog.record(1, "mysql -pprivate");
        assert!(
            catalog
                .list(1, "e", &library, false)
                .iter()
                .any(|s| s.command == "echo alpha")
        );
        assert!(
            catalog
                .list(2, "e", &library, false)
                .iter()
                .all(|s| s.command != "echo alpha")
        );
        assert_eq!(catalog.sessions[&1].history, ["echo alpha"]);
        for i in 0..20 {
            catalog.record(1, &format!("echo item-{i}"));
        }
        assert!(catalog.list(1, "e", &library, true).len() <= 10);
        catalog.close(1);
        assert!(catalog.sessions.get(&1).is_none());
    }

    #[test]
    fn actual_recent_full_line_is_not_hidden_by_builtin_command_tree() {
        let mut catalog = Catalog::default();
        catalog.record(1, "docker logs my-container");
        let results = catalog.list(1, "docker ", &Commands::default(), true);
        assert!(
            results
                .iter()
                .any(|s| s.command == "docker logs my-container")
        );
    }

    #[test]
    fn moves_down_the_docker_tree() {
        let mut c = Catalog::default();
        c.executables.insert("dot".into());
        let library = Commands::default();
        let list = c.list(1, "do", &library, true);
        assert_eq!(list[0].command, "docker ");
        assert!(list.iter().any(|s| s.command == "dot "));
        for input in ["docker", "docker "] {
            let list = c.list(1, input, &library, true);
            assert_eq!(list[0].command, "docker image ");
            assert_eq!(list[1].command, "docker run ");
        }
        let list = c.list(1, "docker image ", &library, true);
        assert_eq!(list[0].command, "docker image ls ");
        assert_eq!(list[1].command, "docker image rm ");
        assert_eq!(list[2].command, "docker image pull ");
        assert!(!list.iter().any(|s| s.command == "docker images "));
    }
    #[test]
    fn options_preserve_the_typed_prefix_locally_and_over_ssh() {
        let catalog = Catalog::default();
        let library = Commands::default();
        for local in [true, false] {
            for (input, expected) in [
                ("chown ", "chown -R "),
                ("chown ", "chown --reference="),
                ("chown --ref", "chown --reference="),
                ("sudo chown -R --ref", "sudo chown -R --reference="),
                ("chmod -", "chmod -R "),
                ("find /tmp -na", "find /tmp -name "),
                ("grep -", "grep -n "),
                ("ssh -", "ssh -p "),
            ] {
                let list = catalog.list(1, input, &library, local);
                assert!(list.iter().any(|s| s.command == expected), "{input}");
                assert!(list.iter().all(|s| s.command.starts_with(input)));
            }
            let list = catalog.list(1, "chown -R ", &library, local);
            assert!(!list.iter().any(|s| s.command == "chown -R -R "));
            for input in [
                "chown -- ",
                "chown alice ",
                "chown --reference=",
                "echo x | chown ",
                "unknown -",
            ] {
                assert!(
                    catalog.list(1, input, &library, local).is_empty(),
                    "{input}"
                );
            }
        }
    }

    #[test]
    fn suggests_apt_subcommands_and_list_options() {
        let mut catalog = Catalog::default();
        let library = Commands::default();
        catalog.record(1, "sudo apt install /home/private/secret.deb");
        catalog.record(1, "apt search internal-package");
        assert_eq!(
            catalog.sessions[&1].recent,
            ["apt search", "sudo apt install"]
        );
        for (input, expected) in [
            ("ap", "apt "),
            ("apt in", "apt install "),
            ("sudo a", "sudo apt "),
            ("sudo apt i", "sudo apt install "),
            ("apt list --up", "apt list --upgradable "),
            ("apt-cache p", "apt-cache policy "),
            ("sudo apt pu", "sudo apt purge "),
        ] {
            let results = catalog.list(1, input, &library, true);
            assert!(
                results.iter().any(|s| s.command == expected),
                "{input}: expected {expected}"
            );
            assert!(
                results
                    .iter()
                    .all(|item| !item.command.contains("{{") && !item.command.contains(" -y"))
            );
        }
        assert!(catalog.list(1, "apt install pr", &library, true).is_empty());
    }

    #[test]
    fn recent_keeps_paths_not_arguments() {
        let mut c = Catalog::default();
        c.record(1, "docker image pull private.example/team/internal");
        c.executables.insert("curl".into());
        c.record(1, "curl --header Authorization:private http://example.test");
        c.record(1, "SECRET=hidden");
        c.record(1, "private-token");
        assert_eq!(c.sessions[&1].recent, ["curl", "docker image pull"]);
        let library = Commands::default();
        let results = c.list(1, "docker image ", &library, true);
        assert!(
            results
                .iter()
                .any(|s| s.command == "docker image pull " && s.hint == "最近使用")
        );
        assert_eq!(c.list(1, "cu", &library, true)[0].hint, "最近使用");
        assert!(
            !c.list(1, "docker ", &library, true)
                .iter()
                .any(|item| item.command == "docker image pull ")
        );
    }

    #[test]
    fn remote_completion_includes_typed_history_and_library() {
        let mut catalog = Catalog::default();
        catalog.executables.insert("curl".into());
        catalog.record(1, "curl --header Authorization:private http://example.test");
        let library = Commands::default();
        catalog.record(1, "curl -I https://example.test");
        let list = catalog.list(1, "cu", &library, false);
        assert_eq!(list[0].command, "curl -I https://example.test");
        assert_eq!(list[0].hint, "历史命令");
        assert!(
            list.iter()
                .all(|s| !s.command.contains("Authorization:private"))
        );
        assert!(
            catalog
                .list(1, "c", &library, false)
                .iter()
                .all(|item| item.hint == "历史命令" || item.hint.starts_with("命令库"))
        );
    }

    #[tokio::test]
    async fn cd_merges_history_with_verified_directories() {
        use crate::system::terminal::metrics::Target;
        let cwd = tempfile::tempdir().unwrap();
        for dir in ["soccer", "somebody"] {
            std::fs::create_dir(cwd.path().join(dir)).unwrap();
        }
        std::fs::write(cwd.path().join("somebody.log"), "").unwrap();
        let mut catalog = Catalog::default();
        catalog.record(1, "cd somebody");
        catalog.record(1, "cd somebody/");
        catalog.record(1, "cd somebody.log");
        let cache = catalog.values(1);
        let source = cache.start("cat so").unwrap();
        cache.finish(
            super::super::completion_values::load(
                source,
                Target::Local,
                Some(cwd.path().display().to_string()),
            )
            .await,
        );
        let library = Commands::default();
        for local in [true, false] {
            let list = catalog.list(1, "cd so", &library, local);
            let commands: Vec<_> = list.iter().map(|item| item.command.as_str()).collect();
            assert_eq!(commands, ["cd somebody/", "cd soccer/"]);
            assert!(
                catalog
                    .list(1, "cat so", &library, local)
                    .iter()
                    .any(|item| item.command == "cat somebody.log")
            );
        }
    }

    #[test]
    fn history_suggests_full_commands_in_latest_order() {
        let mut catalog = Catalog::default();
        catalog.record(1, "ip addr show");
        catalog.record(1, "ip route");
        let library = Commands::default();
        let list = catalog.list(1, "ip", &library, false);
        assert_eq!(list[0].command, "ip route");
        assert_eq!(list[0].hint, "历史命令");
        assert_eq!(list[1].command, "ip addr show");
        assert_eq!(list[1].hint, "历史命令");
    }
}
