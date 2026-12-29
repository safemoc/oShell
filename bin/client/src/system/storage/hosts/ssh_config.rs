use std::path::PathBuf;

use super::{HostUpdate, Store};
use crate::system::ssh::{Auth, Endpoint};

#[derive(Debug, Default, PartialEq, Eq)]
struct Entry {
    name: String,
    address: String,
    user: String,
    port: u16,
    identity_file: String,
}

pub(crate) fn import_default(store: &mut Store) -> Result<(usize, usize), String> {
    let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")) else {
        return Err("无法确定用户主目录。".into());
    };
    let path = PathBuf::from(home).join(".ssh").join("config");
    if !path.exists() {
        return Err("未找到 ~/.ssh/config。".into());
    }
    let text = std::fs::read_to_string(&path).map_err(|_| "无法读取 ~/.ssh/config。".to_owned())?;
    import_text(store, &text)
}

pub(crate) fn import_text(store: &mut Store, text: &str) -> Result<(usize, usize), String> {
    let entries = parse(text);
    let existing = store
        .read()
        .map_err(|error| format!("无法读取主机库。{error}"))?;
    let mut added = 0;
    let mut skipped = 0;
    for entry in entries {
        if existing.hosts.iter().any(|host| {
            host.name == entry.name
                && host.endpoint.address == entry.address
                && host.endpoint.user == entry.user
                && host.endpoint.port == entry.port
        }) {
            skipped += 1;
            continue;
        }
        let endpoint = Endpoint {
            address: entry.address,
            port: entry.port,
            user: entry.user,
            auth: if entry.identity_file.is_empty() {
                Auth::Default
            } else {
                Auth::IdentityFile
            },
            key_path: entry.identity_file,
        };
        store
            .save(
                HostUpdate {
                    id: None,
                    name: &entry.name,
                    group_id: None,
                    notes: "从 ~/.ssh/config 导入",
                    jump_ids: &[],
                    tags: &[],
                    clear_password: false,
                    library_credential_id: None,
                    new_library_credential: None,
                    options: Default::default(),
                },
                &endpoint,
                None,
                None,
            )
            .map_err(|error| format!("无法保存导入主机。{error}"))?;
        added += 1;
    }
    Ok((added, skipped))
}

fn parse(text: &str) -> Vec<Entry> {
    let mut entries = Vec::new();
    let mut current: Option<Entry> = None;
    for raw in text.lines() {
        let line = raw.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        let (key, value) = line
            .split_once(|character: char| character.is_whitespace() || character == '=')
            .unwrap_or((line, ""));
        let key = key.trim().to_ascii_lowercase();
        let value = value.trim().trim_matches('"');
        if key == "host" {
            if let Some(entry) = current.take() {
                entries.push(entry);
            }
            let patterns = value.split_whitespace().collect::<Vec<_>>();
            let alias = (!patterns.iter().any(|pattern| {
                pattern.starts_with('!') || pattern.contains('*') || pattern.contains('?')
            }))
            .then(|| patterns.first().copied())
            .flatten();
            current = alias.map(|name| Entry {
                name: name.to_owned(),
                address: name.to_owned(),
                port: 22,
                ..Entry::default()
            });
            continue;
        }
        let Some(entry) = &mut current else {
            continue;
        };
        match key.as_str() {
            "hostname" if !value.is_empty() => entry.address = value.to_owned(),
            "user" if !value.is_empty() => entry.user = value.to_owned(),
            "port" => {
                if let Ok(port) = value.parse::<u16>() {
                    if port > 0 {
                        entry.port = port;
                    }
                }
            }
            "identityfile" if !value.is_empty() => entry.identity_file = value.to_owned(),
            _ => {}
        }
    }
    if let Some(entry) = current {
        entries.push(entry);
    }
    entries
}

#[cfg(test)]
mod tests {
    use super::parse;

    #[test]
    fn parses_concrete_hosts_with_connection_values() {
        let entries = parse(
            r#"
            Host prod
                HostName 10.0.0.5
                User deploy
                Port 2222
                IdentityFile ~/.ssh/prod
            Host *.internal
                User ignored
            Host staging
                HostName=staging.example.invalid
                User ops
            "#,
        );
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].name, "prod");
        assert_eq!(entries[0].address, "10.0.0.5");
        assert_eq!(entries[0].user, "deploy");
        assert_eq!(entries[0].port, 2222);
        assert_eq!(entries[0].identity_file, "~/.ssh/prod");
        assert_eq!(entries[1].name, "staging");
        assert_eq!(entries[1].address, "staging.example.invalid");
        assert_eq!(entries[1].user, "ops");
    }
}
