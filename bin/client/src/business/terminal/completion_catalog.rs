use super::super::command_templates::Commands;
use std::{
    collections::{BTreeSet, VecDeque},
    env, fs,
};

const LIMIT: usize = 8;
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
    recent: VecDeque<String>,
    // Full command lines typed in this process, kept in memory only.
    history: VecDeque<String>,
}

impl Catalog {
    pub(super) fn record(&mut self, line: &str) {
        if !line.is_empty()
            && line.len() <= HISTORY_MAX_LEN
            && line == line.trim()
            && line.bytes().all(|b| (b' '..=b'~').contains(&b))
        {
            self.history.retain(|item| item != line);
            self.history.push_front(line.to_owned());
            self.history.truncate(HISTORY_LIMIT);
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
        self.recent.retain(|item| item != &key);
        self.recent.push_front(key);
        self.recent.truncate(RECENT_LIMIT);
    }

    pub(super) fn list(&self, input: &str, library: &Commands, local: bool) -> Vec<Suggestion> {
        let mut result = vec![];
        let mut seen = BTreeSet::new();
        let mut push = |command: String, hint: String| {
            if result.len() < LIMIT
                && command.starts_with(input)
                && command.len() > input.len()
                && seen.insert(command.trim_end().to_owned())
            {
                result.push(Suggestion { command, hint });
            }
        };
        // Reserve up to three leading slots for matching recent command paths, without
        // skipping levels in the Docker/APT command tree. Only sanitized paths are used.
        if local {
            for entry in self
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
                .take(3)
            {
                push(format!("{entry} "), "最近使用".into());
            }
            if input.len() < "docker".len() && "docker".starts_with(input) {
                push("docker ".into(), "Docker · 管理容器和镜像".into());
            }
            for (root, hint) in [
                ("apt", "APT · 管理 Debian / Ubuntu 软件包"),
                ("apt-cache", "APT · 查询软件包缓存"),
                ("sudo apt", "APT · 以管理员身份管理软件包"),
            ] {
                if (root != "sudo apt" || input.starts_with("sudo a"))
                    && input.len() < root.len()
                    && root.starts_with(input)
                {
                    push(format!("{root} "), hint.into());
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
                if input == parent
                    || input
                        .strip_prefix(parent)
                        .is_some_and(|s| s.starts_with(' ') && !s[1..].contains(' '))
                {
                    for (name, hint) in children(parent) {
                        let path = format!("{parent} {name}");
                        let hint = if self.recent.contains(&path) {
                            format!("{hint} · 最近使用")
                        } else {
                            (*hint).into()
                        };
                        push(format!("{path} "), hint);
                    }
                    break;
                }
            }
        }
        // Suggest full command lines typed earlier in this process, for both local
        // and SSH terminals. History never leaves the process.
        for entry in self
            .history
            .iter()
            .filter(|entry| entry.starts_with(input) && entry.len() > input.len())
            .take(3)
        {
            push(entry.clone(), "历史命令".into());
        }
        for (name, command) in library.completions(input) {
            push(command.into(), format!("命令库 · {name}"));
        }
        if local && !input.contains(' ') {
            for name in self
                .executables
                .range(input.to_owned()..)
                .take_while(|name| name.starts_with(input))
                .take(LIMIT)
            {
                push(format!("{name} "), "本机可执行命令".into());
            }
        }
        result
    }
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
    fn moves_down_the_docker_tree() {
        let mut c = Catalog::default();
        c.executables.insert("dot".into());
        let library = Commands::default();
        let list = c.list("do", &library, true);
        assert_eq!(list[0].command, "docker ");
        assert!(list.iter().any(|s| s.command == "dot "));
        for input in ["docker", "docker "] {
            let list = c.list(input, &library, true);
            assert_eq!(list[0].command, "docker image ");
            assert_eq!(list[1].command, "docker run ");
        }
        let list = c.list("docker image ", &library, true);
        assert_eq!(list[0].command, "docker image ls ");
        assert_eq!(list[1].command, "docker image rm ");
        assert_eq!(list[2].command, "docker image pull ");
        assert!(!list.iter().any(|s| s.command == "docker images "));
    }
    #[test]
    fn suggests_apt_subcommands_and_list_options() {
        let mut catalog = Catalog::default();
        let library = Commands::default();
        catalog.record("sudo apt install /home/private/secret.deb");
        catalog.record("apt search internal-package");
        assert_eq!(catalog.recent, ["apt search", "sudo apt install"]);
        for (input, expected) in [
            ("ap", "apt "),
            ("apt in", "apt install "),
            ("sudo a", "sudo apt "),
            ("sudo apt i", "sudo apt install "),
            ("apt list --up", "apt list --upgradable "),
            ("apt-cache p", "apt-cache policy "),
            ("sudo apt pu", "sudo apt purge "),
        ] {
            let results = catalog.list(input, &library, true);
            assert_eq!(results[0].command, expected, "{input}");
            assert!(
                results
                    .iter()
                    .all(|item| !item.command.contains("{{") && !item.command.contains(" -y"))
            );
        }
        assert!(catalog.list("apt install pr", &library, true).is_empty());
    }

    #[test]
    fn recent_keeps_paths_not_arguments() {
        let mut c = Catalog::default();
        c.record("docker image pull private.example/team/internal");
        c.executables.insert("curl".into());
        c.record("curl --header Authorization:private http://example.test");
        c.record("SECRET=hidden");
        c.record("private-token");
        assert_eq!(c.recent, ["curl", "docker image pull"]);
        let library = Commands::default();
        let results = c.list("docker image ", &library, true);
        assert_eq!(results[0].command, "docker image pull ");
        assert_eq!(results[0].hint, "最近使用");
        assert_eq!(c.list("cu", &library, true)[0].hint, "最近使用");
        assert!(
            !c.list("docker ", &library, true)
                .iter()
                .any(|item| item.command == "docker image pull ")
        );
    }

    #[test]
    fn remote_completion_includes_typed_history_and_library() {
        let mut catalog = Catalog::default();
        catalog.executables.insert("curl".into());
        catalog.record("curl --header Authorization:private http://example.test");
        let library = Commands::default();
        let list = catalog.list("cu", &library, false);
        assert_eq!(
            list[0].command,
            "curl --header Authorization:private http://example.test"
        );
        assert_eq!(list[0].hint, "历史命令");
        assert!(
            catalog
                .list("c", &library, false)
                .iter()
                .all(|item| item.hint == "历史命令" || item.hint.starts_with("命令库"))
        );
    }

    #[test]
    fn history_suggests_full_commands_in_latest_order() {
        let mut catalog = Catalog::default();
        catalog.record("ip addr show");
        catalog.record("ip route");
        let library = Commands::default();
        let list = catalog.list("ip", &library, false);
        assert_eq!(list[0].command, "ip route");
        assert_eq!(list[0].hint, "历史命令");
        assert_eq!(list[1].command, "ip addr show");
        assert_eq!(list[1].hint, "历史命令");
    }
}
