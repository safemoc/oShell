use std::{fmt, net::Ipv6Addr};

use crate::system::{
    credentials::Secret,
    ssh::{Auth, Endpoint, HostOptions},
    storage::hosts::{Group, Host, HostUpdate, Inventory, SavedCredential, Status},
};

pub(super) fn host_address(host: &Host, show_default_port: bool) -> String {
    let endpoint = &host.endpoint;
    let address = if endpoint.address.contains(':') {
        format!("[{}]", endpoint.address)
    } else {
        endpoint.address.clone()
    };
    let user = if endpoint.user.is_empty() {
        String::new()
    } else {
        format!("{}@", endpoint.user)
    };
    if show_default_port || endpoint.port != 22 {
        format!("{user}{address}:{}", endpoint.port)
    } else {
        format!("{user}{address}")
    }
}

pub(super) fn host_info(host: &Host, password: &str) -> String {
    format!(
        "主机名：{}\nIP：{}\n端口：{}\n用户：{}\n密码：{}\n备注：{}\n标签：{}",
        host.name,
        host.endpoint.address,
        host.endpoint.port,
        host.endpoint.user,
        password,
        host.notes,
        host.tags.join("、"),
    )
}

pub(super) fn ssh_command(host: &Host, inventory: &Inventory) -> Option<String> {
    fn target(input: &str, port: u16, user: &str) -> String {
        let address = if input.contains(':') {
            format!("[{input}]")
        } else {
            input.to_owned()
        };
        let host = if port == 22 {
            address
        } else {
            format!("{address}:{port}")
        };
        if user.is_empty() {
            host
        } else {
            format!("{user}@{host}")
        }
    }

    let route = super::resolve_route(
        inventory,
        Some(host.id),
        &host.endpoint,
        &host.jump_ids,
        &host.options,
    )
    .ok()?;
    if route.proxy.is_some() {
        return None;
    }
    let mut command = String::from("ssh");
    let hops: Vec<_> = route
        .hops
        .iter()
        .map(|hop| target(&hop.endpoint.address, hop.endpoint.port, &hop.endpoint.user))
        .collect();
    if !hops.is_empty() {
        command.push_str(" -J ");
        command.push_str(&hops.join(","));
    }
    if host.endpoint.port != 22 {
        command.push_str(&format!(" -p {}", host.endpoint.port));
    }
    command.push(' ');
    command.push_str(&target(
        &host.endpoint.address,
        host.endpoint.port,
        &host.endpoint.user,
    ));
    Some(command)
}

impl Status {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Online => "在线",
            Self::Offline => "离线",
            Self::Unknown => "未连接",
        }
    }
}

impl Auth {
    pub(super) const EDITOR_CHOICES: [Self; 3] =
        [Self::Default, Self::Password, Self::IdentityFile];
}

impl fmt::Display for Auth {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&crate::i18n::localize(match self {
            Self::Default => "直连",
            Self::Password => "密码",
            Self::Agent => "SSH Agent",
            Self::IdentityFile => "私钥",
        }))
    }
}

impl fmt::Display for Group {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.name)
    }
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
    pub(super) route: super::route::RouteDraft,
    pub(super) auth: Auth,
    pub(super) key_path: String,
    pub(super) private_key: Option<crate::system::credentials::identity::PrivateKey>,
    pub(super) command: String,
    pub(super) password: Secret,
    pub(super) clear_password: bool,
    pub(super) library_credential_id: Option<i64>,
    pub(super) credential_name: Option<String>,
    /// Direct keyring credential copied with a duplicated host.
    pub(super) copy_credential_id: Option<String>,
    pub(super) connect_timeout: String,
    pub(super) auth_timeout: String,
    pub(super) idle_timeout: String,
    pub(super) keepalive: bool,
    pub(super) keepalive_interval: String,
    pub(super) keepalive_count: String,
    pub(super) encoding: String,
    pub(super) backspace: String,
    pub(super) term_type: String,
    pub(super) x11_forward: bool,
    pub(super) startup_command: String,
    pub(super) env_vars: String,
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
            route: Default::default(),
            auth: Auth::Password,
            key_path: String::new(),
            private_key: None,
            command: String::new(),
            password: Secret::default(),
            clear_password: false,
            library_credential_id: None,
            credential_name: None,
            copy_credential_id: None,
            connect_timeout: "15".into(),
            auth_timeout: "30".into(),
            idle_timeout: "0".into(),
            keepalive: true,
            keepalive_interval: "30".into(),
            keepalive_count: "3".into(),
            encoding: "UTF-8".into(),
            backspace: "DEL".into(),
            term_type: "xterm-256color".into(),
            x11_forward: false,
            startup_command: String::new(),
            env_vars: String::new(),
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
            route: super::route::RouteDraft::edit(host),
            auth: host.endpoint.auth,
            key_path: host.endpoint.key_path.clone(),
            private_key: None,
            library_credential_id: host.library_credential_id,
            connect_timeout: host.options.connect_timeout.to_string(),
            auth_timeout: host.options.auth_timeout.to_string(),
            idle_timeout: host.options.idle_timeout.to_string(),
            keepalive: host.options.keepalive,
            keepalive_interval: host.options.keepalive_interval.to_string(),
            keepalive_count: host.options.keepalive_count.to_string(),
            encoding: host.options.encoding.clone(),
            backspace: host.options.backspace.clone(),
            term_type: host.options.term_type.clone(),
            x11_forward: host.options.x11_forward,
            startup_command: host.options.startup_command.clone(),
            env_vars: host.options.env.clone(),
            ..Self::new(host.group.clone(), None)
        }
    }

    pub(super) fn storage_update(&self) -> HostUpdate<'_> {
        HostUpdate {
            id: self.id,
            name: &self.name,
            group_id: self.group.id,
            notes: &self.notes,
            tags: &self.tags,
            jump_ids: &[],
            clear_password: self.clear_password,
            library_credential_id: self.library_credential_id,
            new_library_credential: None,
            options: self.options().unwrap_or_default(),
        }
    }

    pub(super) fn options(&self) -> Result<HostOptions, &'static str> {
        fn number(value: &str, min: u32, max: u32) -> Option<u32> {
            value
                .trim()
                .parse::<u32>()
                .ok()
                .filter(|number| (min..=max).contains(number))
        }
        let connect_timeout =
            number(&self.connect_timeout, 1, 3600).ok_or("连接超时必须为 1–3600 秒。")?;
        let auth_timeout =
            number(&self.auth_timeout, 1, 3600).ok_or("认证超时必须为 1–3600 秒。")?;
        let idle_timeout =
            number(&self.idle_timeout, 0, 1440).ok_or("空闲断开必须为 0–1440 分钟。")?;
        let keepalive_interval =
            number(&self.keepalive_interval, 1, 3600).ok_or("心跳间隔必须为 1–3600 秒。")?;
        let keepalive_count =
            number(&self.keepalive_count, 1, 100).ok_or("失败次数必须为 1–100。")?;
        Ok(HostOptions {
            connect_timeout,
            auth_timeout,
            idle_timeout,
            keepalive: self.keepalive,
            keepalive_interval,
            keepalive_count,
            encoding: self.encoding.clone(),
            backspace: self.backspace.clone(),
            term_type: self.term_type.clone(),
            x11_forward: self.x11_forward,
            startup_command: self.startup_command.trim().to_owned(),
            env: self.env_vars.clone(),
            ..HostOptions::default()
        })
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
        if !valid_username(user) {
            return Err("用户名含有无效字符。");
        }
        let key_path = if self.auth == Auth::IdentityFile {
            if self.private_key.is_some() {
                crate::system::credentials::identity::DRAFT_IDENTITY
            } else {
                self.key_path.trim()
            }
        } else {
            ""
        };
        if self.auth == Auth::IdentityFile && !valid_key_path(key_path) {
            return Err("请输入有效的私钥文件路径。");
        }

        if matches!(self.auth, Auth::Password | Auth::IdentityFile) && !self.password.valid() {
            return Err("密码或私钥口令不能包含换行或空字符，且不能超过 1022 字节。");
        }

        Ok(Endpoint {
            address: address.to_owned(),
            port,
            user: user.to_owned(),
            auth: self.auth,
            key_path: key_path.to_owned(),
        })
    }

    pub(super) fn select_credential(&mut self, choice: Option<&SavedCredential>) {
        self.private_key = None;
        self.library_credential_id = choice.map(|credential| credential.id);
        self.credential_name = None;
        self.copy_credential_id = None;
        self.password = Secret::default();
        self.clear_password = true;
        if let Some(credential) = choice {
            // Older entries had no stored username; keep the user's current choice.
            if !credential.username.is_empty() {
                self.user = credential.username.clone();
            }
            self.auth = if credential.key_path.is_some() {
                Auth::IdentityFile
            } else {
                Auth::Password
            };
            self.key_path = credential.key_path.clone().unwrap_or_default();
        }
    }

    pub(super) fn reusable_name(&self) -> Result<Option<&str>, &'static str> {
        let Some(name) = self.credential_name.as_deref() else {
            return Ok(None);
        };
        let name = name.trim();
        if !valid_name(name) {
            return Err("请输入 1–40 个字符的凭证名称。");
        }
        match self.auth {
            Auth::Password if self.password.expose().is_empty() => {
                Err("请输入要保存到凭证库的密码。")
            }
            Auth::IdentityFile if self.private_key.is_none() => {
                Err("保存到凭证库前，请选择私钥文件或粘贴私钥。")
            }
            Auth::Password | Auth::IdentityFile => Ok(Some(name)),
            _ => Err("此认证方式不使用凭证库。"),
        }
    }

    pub(super) fn import_command(&mut self) -> Result<(), &'static str> {
        let words = shell_words::split(&self.command).map_err(|_| "SSH 命令的引号未闭合。")?;
        let mut words = words.iter().map(String::as_str);
        if words.next() != Some("ssh") {
            return Err("请粘贴以 ssh 开头的命令。");
        }

        let mut candidate = self.clone();
        candidate.select_credential(None);
        candidate.port = "22".to_owned();
        candidate.user.clear();
        if candidate.auth == Auth::IdentityFile {
            candidate.auth = Auth::Default;
        }
        candidate.password = Secret::default();
        candidate.key_path.clear();
        candidate.private_key = None;
        let mut destination = None;
        while let Some(word) = words.next() {
            match word {
                "-p" => candidate.port = words.next().ok_or("-p 后需要端口号。")?.to_owned(),
                "-l" => candidate.user = words.next().ok_or("-l 后需要用户名。")?.to_owned(),
                "-i" => {
                    candidate.auth = Auth::IdentityFile;
                    let path = words.next().ok_or("-i 后需要私钥路径。")?;
                    if crate::system::credentials::identity::managed(path)
                        || path == crate::system::credentials::identity::DRAFT_IDENTITY
                    {
                        return Err("-i 后需要外部私钥文件路径。");
                    }
                    candidate.key_path = path.to_owned();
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

pub(super) fn valid_username(user: &str) -> bool {
    !user.chars().any(|c| {
        c.is_control()
            || c.is_whitespace()
            || matches!(
                c,
                '@' | '%' | '$' | '`' | '\'' | '"' | '\\' | ';' | '&' | '|'
            )
    })
}

pub(super) fn valid_name(value: &str) -> bool {
    !value.is_empty() && value.chars().count() <= 40 && !value.chars().any(char::is_control)
}

pub(super) fn valid_key_path(value: &str) -> bool {
    !value.is_empty() && !value.chars().any(char::is_control)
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

    #[test]
    fn host_info_copies_requested_fields_in_order() {
        let host = Host {
            id: 1,
            stable_id: "stable".into(),
            name: "Prod".into(),
            endpoint: Endpoint {
                address: "192.0.2.10".into(),
                port: 2222,
                user: "deploy".into(),
                auth: Auth::Password,
                key_path: String::new(),
            },
            options: Default::default(),
            group: Group::ungrouped(),
            notes: "line one\nline two".into(),
            jump_ids: Vec::new(),
            tags: vec!["web".into(), "prod".into()],
            status: Status::Unknown,
            favorite: false,
            last_used_order: None,
            recent_sessions: Vec::new(),
            credential_id: Some("secret-id".into()),
            library_credential_id: None,
        };

        assert_eq!(
            host_info(&host, "pa55word"),
            "主机名：Prod\nIP：192.0.2.10\n端口：2222\n用户：deploy\n密码：pa55word\n备注：line one\nline two\n标签：web、prod"
        );
    }
}

#[cfg(test)]
#[test]
fn editor_hides_agent_without_changing_legacy_auth_values() {
    assert_eq!(Auth::from_db(2), Auth::Agent);
    assert!(!Auth::EDITOR_CHOICES.contains(&Auth::Agent));
}
