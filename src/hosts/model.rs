use std::{fmt, net::Ipv6Addr};

use super::credentials::Secret;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[repr(i64)]
pub(super) enum Status {
    #[default]
    Unknown = 0,
    Online = 1,
    Offline = 2,
}

impl Status {
    pub(super) const ALL: [Self; 3] = [Self::Online, Self::Offline, Self::Unknown];

    pub(super) fn from_db(value: i64) -> Self {
        match value {
            1 => Self::Online,
            2 => Self::Offline,
            _ => Self::Unknown,
        }
    }

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Online => "在线",
            Self::Offline => "离线",
            Self::Unknown => "未连接",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[repr(i64)]
pub(crate) enum Auth {
    #[default]
    Default = 0,
    Password = 1,
    Agent = 2,
    IdentityFile = 3,
}

impl Auth {
    pub(super) const ALL: [Self; 4] = [
        Self::Default,
        Self::Password,
        Self::Agent,
        Self::IdentityFile,
    ];

    pub(super) fn from_db(value: i64) -> Self {
        match value {
            1 => Self::Password,
            2 => Self::Agent,
            3 => Self::IdentityFile,
            _ => Self::Default,
        }
    }
}

impl fmt::Display for Auth {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Default => "系统默认",
            Self::Password => "密码",
            Self::Agent => "SSH Agent",
            Self::IdentityFile => "私钥文件",
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Endpoint {
    pub(crate) address: String,
    pub(crate) port: u16,
    pub(crate) user: String,
    pub(crate) auth: Auth,
    pub(crate) key_path: String,
}

#[derive(Debug, Clone)]
pub(super) struct Host {
    pub(super) id: i64,
    pub(super) name: String,
    pub(super) endpoint: Endpoint,
    pub(super) group: Group,
    pub(super) notes: String,
    pub(super) tags: Vec<String>,
    pub(super) status: Status,
    pub(super) credential_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Group {
    pub(super) id: Option<i64>,
    pub(super) parent_id: Option<i64>,
    pub(super) color: u8,
    pub(super) name: String,
}

impl Group {
    pub(super) fn ungrouped() -> Self {
        Self {
            id: None,
            parent_id: None,
            color: 0,
            name: "未分组".to_owned(),
        }
    }
}

impl fmt::Display for Group {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.name)
    }
}

#[derive(Debug, Clone, Default)]
pub(super) struct Inventory {
    pub(super) hosts: Vec<Host>,
    pub(super) groups: Vec<Group>,
    pub(super) tags: Vec<String>,
}

impl Inventory {
    pub(super) fn ancestors<'a>(&'a self, group: &'a Group) -> impl Iterator<Item = &'a Group> {
        std::iter::successors(Some(group), |entry| {
            entry
                .parent_id
                .and_then(|parent| self.groups.iter().find(|entry| entry.id == Some(parent)))
        })
        .take(self.groups.len() + 1)
    }

    pub(super) fn path(&self, group: &Group) -> String {
        let mut names = self
            .ancestors(group)
            .map(|entry| entry.name.as_str())
            .collect::<Vec<_>>();
        names.reverse();
        names.join(" › ")
    }

    pub(super) fn in_group(&self, host: &Host, group: &Group) -> bool {
        self.ancestors(&host.group)
            .any(|entry| entry.id == group.id)
    }

    pub(super) fn group_tree(&self) -> Vec<(&Group, usize)> {
        let mut remaining = self
            .groups
            .iter()
            .rev()
            .filter(|group| group.parent_id.is_none())
            .map(|group| (group, 0))
            .collect::<Vec<_>>();
        let mut ordered = Vec::with_capacity(self.groups.len());
        while let Some((group, depth)) = remaining.pop() {
            ordered.push((group, depth));
            remaining.extend(
                self.groups
                    .iter()
                    .rev()
                    .filter(|entry| entry.parent_id == group.id)
                    .map(|entry| (entry, depth + 1)),
            );
        }
        ordered
    }
}

#[derive(Debug, Clone)]
pub(super) struct Draft {
    pub(super) id: Option<i64>,
    pub(super) name: String,
    pub(super) address: String,
    pub(super) port: String,
    pub(super) user: String,
    pub(super) group: Group,
    pub(super) notes: String,
    pub(super) tags: Vec<String>,
    pub(super) new_tag: String,
    pub(super) auth: Auth,
    pub(super) key_path: String,
    pub(super) command: String,
    pub(super) password: Secret,
    pub(super) clear_password: bool,
}

impl Draft {
    pub(super) fn new(group: Group, tag: Option<&str>) -> Self {
        Self {
            id: None,
            name: String::new(),
            address: String::new(),
            port: "22".to_owned(),
            user: String::new(),
            group,
            notes: String::new(),
            tags: tag.into_iter().map(str::to_owned).collect(),
            new_tag: String::new(),
            auth: Auth::Password,
            key_path: String::new(),
            command: String::new(),
            password: Secret::default(),
            clear_password: false,
        }
    }

    pub(super) fn edit(host: &Host) -> Self {
        Self {
            id: Some(host.id),
            name: host.name.clone(),
            address: host.endpoint.address.clone(),
            port: host.endpoint.port.to_string(),
            user: host.endpoint.user.clone(),
            notes: host.notes.clone(),
            tags: host.tags.clone(),
            auth: host.endpoint.auth,
            key_path: host.endpoint.key_path.clone(),
            ..Self::new(host.group.clone(), None)
        }
    }

    pub(super) fn endpoint(&self) -> Result<Endpoint, &'static str> {
        let address = self.address.trim();
        let address = address
            .strip_prefix('[')
            .and_then(|inner| inner.strip_suffix(']'))
            .unwrap_or(address);
        let ipv6 = address
            .split_once('%')
            .map_or(address, |(ip, _)| ip)
            .parse::<Ipv6Addr>()
            .is_ok();
        let valid_host = address
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'));
        let valid_zone = address.split_once('%').is_none_or(|(_, zone)| {
            !zone.is_empty()
                && zone
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
        });
        if address.is_empty() || address.starts_with('-') || !(valid_host || ipv6 && valid_zone) {
            return Err("请输入有效的域名或 IP 地址。");
        }

        let port = self
            .port
            .trim()
            .parse::<u16>()
            .ok()
            .filter(|port| *port > 0)
            .ok_or("请输入 1–65535 之间的端口号。")?;
        let user = self.user.trim();
        if user.chars().any(|c| {
            c.is_control()
                || c.is_whitespace()
                || matches!(
                    c,
                    '@' | '%' | '$' | '`' | '\'' | '"' | '\\' | ';' | '&' | '|'
                )
        }) {
            return Err("用户名含有无效字符。");
        }
        let key_path = if self.auth == Auth::IdentityFile {
            self.key_path.trim()
        } else {
            ""
        };
        if self.auth == Auth::IdentityFile
            && (key_path.is_empty() || key_path.chars().any(char::is_control))
        {
            return Err("请输入有效的私钥文件路径。");
        }

        if self.auth == Auth::Password && !self.password.valid() {
            return Err("密码不能包含换行或空字符，且不能超过 1022 字节。");
        }

        Ok(Endpoint {
            address: address.to_owned(),
            port,
            user: user.to_owned(),
            auth: self.auth,
            key_path: key_path.to_owned(),
        })
    }

    pub(super) fn import_command(&mut self) -> Result<(), &'static str> {
        let words = shell_words::split(&self.command).map_err(|_| "SSH 命令的引号未闭合。")?;
        let mut words = words.iter().map(String::as_str);
        if words.next() != Some("ssh") {
            return Err("请粘贴以 ssh 开头的命令。");
        }

        let mut candidate = self.clone();
        candidate.port = "22".to_owned();
        candidate.user.clear();
        if candidate.auth == Auth::IdentityFile {
            candidate.auth = Auth::Default;
        }
        candidate.password = Secret::default();
        candidate.key_path.clear();
        let mut destination = None;
        while let Some(word) = words.next() {
            match word {
                "-p" => candidate.port = words.next().ok_or("-p 后需要端口号。")?.to_owned(),
                "-l" => candidate.user = words.next().ok_or("-l 后需要用户名。")?.to_owned(),
                "-i" => {
                    candidate.auth = Auth::IdentityFile;
                    candidate.key_path = words.next().ok_or("-i 后需要私钥路径。")?.to_owned();
                }
                _ if word.starts_with('-') || destination.is_some() => {
                    return Err("支持 ssh [用户@]地址，以及 -p、-l、-i 参数。");
                }
                _ => destination = Some(word),
            }
        }
        let destination = destination.ok_or("SSH 命令缺少主机地址。")?;
        if let Some((user, address)) = destination.split_once('@') {
            if user.is_empty() {
                return Err("@ 前需要用户名。");
            }
            candidate.user = user.to_owned();
            candidate.address = address.to_owned();
        } else {
            candidate.address = destination.to_owned();
        }
        let endpoint = candidate.endpoint()?;
        candidate.address = endpoint.address;
        *self = candidate;
        Ok(())
    }
}

pub(super) fn valid_name(value: &str) -> bool {
    !value.is_empty() && value.chars().count() <= 40 && !value.chars().any(char::is_control)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn imports_ipv6_and_quoted_identity_path() {
        let mut draft = Draft::new(Group::ungrouped(), None);
        draft.command = "ssh -i '/keys/dev key' ops@[::1] -p 2222".into();
        draft.import_command().unwrap();
        let endpoint = draft.endpoint().unwrap();
        assert_eq!(endpoint.address, "::1");
        assert_eq!(endpoint.user, "ops");
        assert_eq!(endpoint.port, 2222);
        assert_eq!(endpoint.auth, Auth::IdentityFile);
        assert_eq!(endpoint.key_path, "/keys/dev key");

        draft.command = "ssh host -p 65536".into();
        assert!(draft.import_command().is_err());
        assert_eq!(draft.endpoint().unwrap(), endpoint);
    }
}
