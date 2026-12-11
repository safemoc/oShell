use super::super::command_templates::Commands;
use std::{
    collections::{BTreeSet, VecDeque},
    env, fs,
};

const LIMIT: usize = 8;
const RECENT_LIMIT: usize = 24;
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

pub(super) struct Suggestion {
    pub(super) command: String,
    pub(super) hint: String,
}

#[derive(Default)]
pub(super) struct Catalog {
    pub(super) executables: BTreeSet<String>,
    recent: VecDeque<String>,
}

impl Catalog {
    pub(super) fn record(&mut self, line: &str) {
        // Retain a command name (or a recognized Docker command path), never arguments.
        let mut words = line.split_ascii_whitespace();
        let Some(first) = words.next().filter(|name| valid_name(name)) else {
            return;
        };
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
        }
        self.recent.retain(|item| item != &key);
        self.recent.push_front(key);
        self.recent.truncate(RECENT_LIMIT);
    }

    pub(super) fn list(&self, input: &str, library: &Commands) -> Vec<Suggestion> {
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
        if input.len() < "docker".len() && "docker".starts_with(input) {
            push("docker ".into(), "Docker · 管理容器和镜像".into());
        }
        for parent in [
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
        for entry in &self.recent {
            // Keep hierarchy suggestions one token at a time.
            if !entry.starts_with("docker ") || !input.starts_with("docker") {
                push(format!("{entry} "), "最近使用".into());
            } else if input.matches(' ').count() + 1 >= entry.matches(' ').count() {
                push(format!("{entry} "), "最近使用".into());
            }
        }
        for (name, command) in library.completions(input) {
            push(command.into(), format!("命令库 · {name}"));
        }
        if !input.contains(' ') {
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
        let list = c.list("do", &library);
        assert_eq!(list[0].command, "docker ");
        assert!(list.iter().any(|s| s.command == "dot "));
        for input in ["docker", "docker "] {
            let list = c.list(input, &library);
            assert_eq!(list[0].command, "docker image ");
            assert_eq!(list[1].command, "docker run ");
        }
        let list = c.list("docker image ", &library);
        assert_eq!(list[0].command, "docker image ls ");
        assert_eq!(list[1].command, "docker image rm ");
        assert_eq!(list[2].command, "docker image pull ");
        assert!(!list.iter().any(|s| s.command == "docker images "));
    }
    #[test]
    fn recent_keeps_paths_not_arguments() {
        let mut c = Catalog::default();
        c.record("docker image pull private.example/team/internal");
        c.record("curl --header Authorization:private http://example.test");
        c.record("SECRET=hidden");
        assert_eq!(c.recent, ["curl", "docker image pull"]);
    }
}
