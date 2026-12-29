use crate::system::{
    terminal::metrics::Target,
    transfer::{Kind, sftp},
};
use std::time::Duration;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Source {
    Users,
    Groups,
    Directory(String),
}

#[derive(Clone, Debug)]
pub(crate) struct Values {
    pub(super) source: Source,
    names: Vec<String>,
}

struct Request<'a> {
    source: Source,
    partial: &'a str,
}

fn ownership(token: &str, group_only: bool) -> Request<'_> {
    if group_only {
        Request {
            source: Source::Groups,
            partial: token,
        }
    } else if let Some((_, group)) = token.split_once(':') {
        Request {
            source: Source::Groups,
            partial: group,
        }
    } else {
        Request {
            source: Source::Users,
            partial: token,
        }
    }
}

pub(super) fn is_cd(input: &str) -> bool {
    input
        .strip_prefix("sudo ")
        .unwrap_or(input)
        .starts_with("cd ")
}

fn request(input: &str) -> Option<Request<'_>> {
    if input.starts_with(' ') {
        return None;
    }
    let line = input.strip_prefix("sudo ").unwrap_or(input);
    let split = line
        .rmatch_indices(' ')
        .find(|(i, _)| !line[..*i].ends_with('\\'))?
        .0;
    let (before, token) = (&line[..split], &line[split + 1..]);
    if before.contains([';', '|', '&', '<', '>', '\'', '"', '`', '$']) {
        return None;
    }
    let mut words = before.split_ascii_whitespace();
    let command = words.next()?;
    let mut reference = false;
    let mut operands = 0;
    let mut options = true;
    for word in words {
        if options && word == "--" {
            options = false;
        } else if options && word.starts_with('-') {
            reference |= word.starts_with("--reference=");
        } else {
            operands += 1;
        }
    }
    if command == "chown"
        && options
        && let Some(owner) = token.strip_prefix("--from=")
    {
        return Some(ownership(owner, false));
    }
    let path = if options && token.starts_with('-') {
        if !matches!(command, "chown" | "chgrp" | "chmod") {
            return None;
        }
        token.strip_prefix("--reference=")?
    } else {
        match command {
            "chown" | "chgrp" if operands == 0 && !reference => {
                return Some(ownership(token, command == "chgrp"));
            }
            "chown" | "chgrp" | "chmod" if reference || operands > 0 => token,
            "ls" | "cd" | "cat" | "stat" | "du" | "file" | "realpath" | "cp" | "mv" | "rm"
            | "rmdir" | "touch" | "less" => token,
            _ => return None,
        }
    };
    let (dir, partial) = path.split_at(path.rfind('/').map_or(0, |i| i + 1));
    if dir.starts_with('~') || path.contains(['$', '`', '\'', '"', ';', '|', '&', '<', '>']) {
        return None;
    }
    Some(Request {
        source: Source::Directory(dir.replace("\\ ", " ")),
        partial,
    })
}

#[derive(Default)]
pub(super) struct Cache {
    values: Option<Values>,
    pending: bool,
    discard_pending: bool,
}

impl Cache {
    pub(super) fn start(&mut self, input: &str) -> Option<Source> {
        let source = request(input)?.source;
        if self.pending || self.values.as_ref().is_some_and(|v| v.source == source) {
            return None;
        }
        self.pending = true;
        Some(source)
    }

    pub(super) fn reset(&mut self) {
        self.values = None;
        self.discard_pending = self.pending;
    }

    pub(super) fn finish(&mut self, values: Values) {
        self.pending = false;
        if !std::mem::take(&mut self.discard_pending) {
            self.values = Some(values);
        }
    }

    pub(super) fn suggest(&self, input: &str, mut push: impl FnMut(String, &'static str)) {
        let Some(values) = &self.values else { return };
        let Some(query) = request(input).filter(|q| q.source == values.source) else {
            return;
        };
        let hint = match values.source {
            Source::Users => "用户",
            Source::Groups => "用户组",
            Source::Directory(_) => "文件路径",
        };
        let prefix = &input[..input.len() - query.partial.len()];
        for name in values
            .names
            .iter()
            .filter(|name| {
                (!is_cd(input) || name.ends_with('/'))
                    && name.starts_with(query.partial)
                    && name.len() > query.partial.len()
                    && (!name.starts_with('.') || query.partial.starts_with('.'))
                    && !(name.starts_with('-') && prefix.ends_with(' '))
            })
            .take(10)
        {
            push(format!("{prefix}{name}"), hint);
        }
    }
}

pub(super) async fn load(source: Source, target: Target, cwd: Option<String>) -> Values {
    let mut names = match &source {
        Source::Users | Source::Groups => {
            let groups = source == Source::Groups;
            tokio::task::spawn_blocking(move || target.account_names(groups))
                .await
                .unwrap_or_default()
        }
        Source::Directory(dir) => directory(target, cwd, dir).await.unwrap_or_default(),
    };
    names.sort_unstable();
    if !matches!(source, Source::Directory(_))
        && let Ok(index) = names.binary_search_by(|name| name.as_str().cmp("root"))
    {
        names[..=index].rotate_right(1);
    }
    names.dedup();
    Values { source, names }
}

fn filename(name: &str, directory: bool) -> Option<String> {
    if name.is_empty()
        || name.len() > 255
        || !name
            .bytes()
            .all(|b| (b' '..=b'~').contains(&b) && b != b'/')
    {
        return None;
    }
    let mut escaped = String::new();
    for c in name.chars() {
        if !c.is_ascii_alphanumeric() && !"_./-+:,@%".contains(c) {
            escaped.push('\\');
        }
        escaped.push(c);
    }
    if directory {
        escaped.push('/');
    }
    Some(escaped)
}

async fn directory(target: Target, cwd: Option<String>, dir: &str) -> Option<Vec<String>> {
    let path = if dir.starts_with('/') {
        dir.to_owned()
    } else {
        format!("{}/{}", cwd?.trim_end_matches('/'), dir)
    };
    match target {
        Target::Local => tokio::task::spawn_blocking(move || {
            Some(
                std::fs::read_dir(path)
                    .ok()?
                    .take(4096)
                    .flatten()
                    .filter_map(|entry| {
                        filename(entry.file_name().to_str()?, entry.path().is_dir())
                    })
                    .collect(),
            )
        })
        .await
        .ok()?,
        Target::Remote { socket, endpoint } => {
            let target = sftp::Target::multiplexed(socket, endpoint);
            let listing = tokio::time::timeout(
                Duration::from_secs(4),
                sftp::completion_entries(target, path),
            )
            .await
            .ok()?
            .ok()?;
            Some(
                listing
                    .iter()
                    .take(4096)
                    .filter_map(|entry| filename(&entry.name, entry.kind == Kind::Folder))
                    .collect(),
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn candidates(input: &str, source: Source, names: &[&str]) -> Vec<String> {
        let mut cache = Cache::default();
        assert_eq!(cache.start(input), Some(source.clone()));
        cache.finish(Values {
            source,
            names: names.iter().map(|s| s.to_string()).collect(),
        });
        let mut result = Vec::new();
        cache.suggest(input, |command, _| result.push(command));
        result
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn local_accounts_are_never_used_for_a_disconnected_ssh_session() {
        let temp = tempfile::tempdir().unwrap();
        let remote = Target::Remote {
            socket: temp.path().join("missing-control-socket"),
            endpoint: crate::system::ssh::Endpoint {
                address: "127.0.0.1".into(),
                port: 22,
                user: "oshell-test".into(),
                auth: crate::system::ssh::Auth::Default,
                key_path: String::new(),
            },
        };
        for source in [Source::Users, Source::Groups] {
            let local = load(source.clone(), Target::Local, None).await;
            assert!(local.names.iter().any(|n| n == "root"));
            assert!(load(source, remote.clone(), None).await.names.is_empty());
        }
    }

    #[test]
    fn sessions_keep_separate_candidates_and_leave_room_for_flags() {
        use super::super::completion_catalog::Catalog;
        use crate::business::command_templates::Commands;
        let mut catalog = Catalog::default();
        let commands = Commands::default();
        catalog.values(1).finish(Values {
            source: Source::Users,
            names: (0..20).map(|i| format!("account{i}")).collect(),
        });
        let suggestions = catalog.list(1, "chown ", &commands, false);
        for expected in ["chown account0", "chown -R ", "chown --reference="] {
            assert!(suggestions.iter().any(|s| s.command == expected));
        }
        assert!(catalog.list(2, "chown acc", &commands, true).is_empty());
        catalog.close(1);
        assert!(catalog.list(1, "chown acc", &commands, false).is_empty());
    }

    #[test]
    fn ownership_switches_sources_without_replacing_the_prefix() {
        assert_eq!(
            candidates("chown ", Source::Users, &["alice"]),
            ["chown alice"]
        );
        assert_eq!(
            candidates("sudo chown -R al", Source::Users, &["alice", "bob"]),
            ["sudo chown -R alice"]
        );
        assert_eq!(
            candidates("chown alice:", Source::Groups, &["staff"]),
            ["chown alice:staff"]
        );
        assert_eq!(
            candidates("chown :st", Source::Groups, &["staff"]),
            ["chown :staff"]
        );
        assert_eq!(
            candidates("chgrp st", Source::Groups, &["staff"]),
            ["chgrp staff"]
        );
        assert_eq!(
            candidates("chown --from=alice:st", Source::Groups, &["staff"]),
            ["chown --from=alice:staff"]
        );
        assert_eq!(
            candidates(
                "chown --reference=/etc/pa",
                Source::Directory("/etc/".into()),
                &["passwd"]
            ),
            ["chown --reference=/etc/passwd"]
        );
        assert_eq!(
            candidates(
                "chown alice:staff ./fi",
                Source::Directory("./".into()),
                &["file"]
            ),
            ["chown alice:staff ./file"]
        );
        for input in [
            "echo chown ",
            "sudo chown -",
            "chown --ref",
            "chown --reference=$(id)/",
            " chown ",
        ] {
            assert!(request(input).is_none(), "{input}");
        }
    }

    #[test]
    fn old_directory_results_are_discarded_after_a_new_prompt() {
        let mut cache = Cache::default();
        let source = cache.start("chown --reference=").unwrap();
        cache.reset();
        cache.finish(Values {
            source,
            names: vec!["old".into()],
        });
        assert!(cache.values.is_none());
        assert!(cache.start("chown --reference=").is_some());
    }

    #[test]
    fn cd_filters_files_before_limiting_cached_paths() {
        let mut names = vec!["somebody.log"; 12];
        names.push("somebody/");
        assert_eq!(
            candidates("cd so", Source::Directory(String::new()), &names),
            ["cd somebody/"]
        );
        assert_eq!(
            candidates(
                "sudo cd /tmp/so",
                Source::Directory("/tmp/".into()),
                &["somebody.log", "somebody/"]
            ),
            ["sudo cd /tmp/somebody/"]
        );
    }

    #[tokio::test]
    async fn relative_paths_use_the_session_directory_and_escape_shell_characters() {
        let cwd = tempfile::tempdir().unwrap();
        std::fs::create_dir(cwd.path().join("my dir")).unwrap();
        std::fs::write(cwd.path().join("my dir/a $(id)"), "").unwrap();
        let cwd = cwd.path().to_str().unwrap().to_owned();
        let mut cache = Cache::default();
        for (input, expected) in [
            ("chown --reference=", r"chown --reference=my\ dir/"),
            (
                r"chown --reference=my\ dir/a",
                r"chown --reference=my\ dir/a\ \$\(id\)",
            ),
        ] {
            let source = cache.start(input).unwrap();
            cache.finish(load(source, Target::Local, Some(cwd.clone())).await);
            let mut items = Vec::new();
            cache.suggest(input, |item, _| items.push(item));
            assert_eq!(items, [expected]);
        }
    }
}
