mod askpass;

use std::{
    fs,
    io::{self, Write},
};

use iced_term::Terminal;
use tempfile::{Builder, TempDir, TempPath};

use super::{credentials::Source, terminal};
use askpass::Bridge;
pub(crate) use askpass::{Prompt, PromptKind, helper};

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
    pub(crate) fn from_db(value: i64) -> Self {
        match value {
            1 => Self::Password,
            2 => Self::Agent,
            3 => Self::IdentityFile,
            _ => Self::Default,
        }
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

pub(crate) enum ConnectionResult {
    Connected,
    Failed(String),
    Cancelled,
}

pub(crate) struct SshSession {
    trace: TempPath,
    control: Option<TempDir>,
    _jump_config: Option<TempPath>,
    bridge: Option<Bridge>,
    pub(crate) pending: bool,
}

impl SshSession {
    pub(crate) fn open(
        id: u64,
        endpoint: &Endpoint,
        hops: &[Endpoint],
        test: bool,
        credential: Source,
    ) -> io::Result<(Terminal, Self)> {
        let trace = Builder::new()
            .prefix("oshell-ssh-")
            .tempfile()?
            .into_temp_path();
        let bridge = Bridge::start(trace.to_path_buf(), endpoint, credential)?;
        let control = (cfg!(unix) && !test)
            .then(|| Builder::new().prefix("os-mux-").tempdir().ok())
            .flatten()
            .filter(|dir| dir.path().join("s").as_os_str().len() <= 75);
        if !hops.is_empty() && !validate_jump_destination(endpoint) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "跳板链路目标地址或账户无效",
            ));
        }
        let jump = jump_profile(hops)?;
        let mut args = vec![
            "-v".into(),
            "-o".into(),
            "ConnectTimeout=10".into(),
            "-o".into(),
            "BatchMode=no".into(),
            "-o".into(),
            "StrictHostKeyChecking=ask".into(),
            "-o".into(),
            "FingerprintHash=sha256".into(),
            "-S".into(),
            control.as_ref().map_or_else(
                || "none".into(),
                |dir| dir.path().join("s").to_string_lossy().into_owned(),
            ),
            "-E".into(),
            trace.to_string_lossy().into_owned(),
            "-p".into(),
            endpoint.port.to_string(),
        ];
        if let Some((config, aliases)) = &jump {
            args.extend([
                "-F".into(),
                config.to_string_lossy().into_owned(),
                "-J".into(),
                aliases.clone(),
            ]);
        }
        if control.is_some() {
            args.extend([
                "-o".into(),
                "ControlMaster=yes".into(),
                "-o".into(),
                "ControlPersist=no".into(),
            ]);
        }
        if !endpoint.user.is_empty() {
            args.extend(["-l".into(), endpoint.user.clone()]);
        }
        match endpoint.auth {
            Auth::Default => {}
            Auth::Password => args.extend([
                "-o".into(),
                "PreferredAuthentications=password,keyboard-interactive".into(),
            ]),
            Auth::Agent => args.extend([
                "-o".into(),
                "PreferredAuthentications=publickey".into(),
                "-o".into(),
                "IdentityFile=none".into(),
                "-o".into(),
                "IdentitiesOnly=no".into(),
            ]),
            Auth::IdentityFile => args.extend([
                "-o".into(),
                "PreferredAuthentications=publickey".into(),
                "-o".into(),
                "IdentitiesOnly=yes".into(),
                "-i".into(),
                endpoint.key_path.clone(),
            ]),
        }
        args.extend([
            if test { "-T" } else { "-t" }.into(),
            "--".into(),
            endpoint.address.clone(),
        ]);
        if test {
            args.push("exit".into());
        }
        let terminal = terminal::open(id, "ssh".into(), args, bridge.environment()?)?;
        Ok((
            terminal,
            Self {
                trace,
                control,
                _jump_config: jump.map(|(path, _)| path),
                bridge: Some(bridge),
                pending: true,
            },
        ))
    }

    pub(crate) fn monitor_socket(&self) -> Option<std::path::PathBuf> {
        self.control.as_ref().map(|dir| dir.path().join("s"))
    }

    pub(crate) fn next_prompt(&self) -> Option<Prompt> {
        self.bridge.as_ref()?.next_prompt()
    }

    pub(crate) fn observe(&mut self, ended: bool, cancelled: bool) -> Option<ConnectionResult> {
        if !self.pending {
            return None;
        }
        let log = fs::read(&self.trace).unwrap_or_default();
        let log = String::from_utf8_lossy(&log);
        let authenticated = log.lines().any(authenticated_line);
        let result = if authenticated {
            ConnectionResult::Connected
        } else if cancelled {
            ConnectionResult::Cancelled
        } else if ended {
            let detail: String = log
                .lines()
                .rev()
                .find(|line| !line.trim().is_empty() && !line.starts_with("debug1:"))
                .unwrap_or_default()
                .chars()
                .filter(|c| !c.is_control())
                .take(220)
                .collect();
            let error = if log.contains("REMOTE HOST IDENTIFICATION HAS CHANGED") {
                "SSH 主机指纹发生变化。请先核对服务器的新指纹。".to_owned()
            } else if detail.is_empty() {
                "SSH 连接失败。请检查系统 OpenSSH 和连接配置。".to_owned()
            } else {
                format!("SSH 连接失败。{detail}")
            };
            ConnectionResult::Failed(error)
        } else {
            return None;
        };
        self.pending = false;
        self.bridge = None;
        Some(result)
    }
}

pub(crate) fn validate_jump_destination(endpoint: &Endpoint) -> bool {
    let basic = |value: &str, punctuation: &[u8]| {
        !value.starts_with('-')
            && value
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || punctuation.contains(&b))
    };
    !endpoint.address.is_empty()
        && basic(&endpoint.address, b".-_:")
        && basic(&endpoint.user, b".-_")
        && endpoint.port != 0
}

fn config_key_path(endpoint: &Endpoint) -> String {
    if cfg!(windows) {
        endpoint.key_path.replace('\\', "/")
    } else {
        endpoint.key_path.clone()
    }
}

pub(crate) fn validate_hop(endpoint: &Endpoint) -> bool {
    matches!(
        endpoint.auth,
        Auth::Default | Auth::Agent | Auth::IdentityFile
    ) && validate_jump_destination(endpoint)
        && (endpoint.auth != Auth::IdentityFile
            || (!endpoint.key_path.is_empty()
                && !config_key_path(endpoint)
                    .chars()
                    .any(|c| c.is_control() || matches!(c, '"' | '\\' | '$' | '%'))))
}

fn jump_profile(hops: &[Endpoint]) -> io::Result<Option<(TempPath, String)>> {
    if hops.is_empty() {
        return Ok(None);
    }
    let mut config = Builder::new().prefix("oshell-jump-").tempfile()?;
    let mut aliases = Vec::new();
    for (i, endpoint) in hops.iter().enumerate() {
        if i >= 6 || !validate_hop(endpoint) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "跳板地址、账户或认证方式无效",
            ));
        }
        let alias = format!("oshell-hop-{i}");
        aliases.push(alias.clone());
        writeln!(
            config,
            "Host {alias}\n  HostName {}\n  Port {}",
            endpoint.address, endpoint.port
        )?;
        writeln!(
            config,
            "  BatchMode yes\n  StrictHostKeyChecking yes\n  ForwardAgent no\n  PreferredAuthentications publickey\n  ConnectTimeout 10"
        )?;
        if !endpoint.user.is_empty() {
            writeln!(config, "  User {}", endpoint.user)?;
        }
        match endpoint.auth {
            Auth::Agent => writeln!(config, "  IdentityFile none\n  IdentitiesOnly no")?,
            Auth::IdentityFile => writeln!(
                config,
                "  IdentityFile \"{}\"\n  IdentitiesOnly yes",
                config_key_path(endpoint)
            )?,
            _ => {}
        }
    }
    config.flush()?;
    Ok(Some((config.into_temp_path(), aliases.join(","))))
}

fn authenticated_line(line: &str) -> bool {
    // Both messages are emitted only after SSH2_MSG_USERAUTH_SUCCESS.
    (line.starts_with("Authenticated to ") && line.contains(" using \"") && line.ends_with("\"."))
        || (line.starts_with("debug1: Authentication succeeded (") && line.ends_with(")."))
}

#[cfg(test)]
mod tests {
    use super::{Auth, Endpoint, authenticated_line, jump_profile, validate_hop};

    #[test]
    fn config_preserves_order_and_does_not_offer_password_or_unverified_hops() {
        let mut hop = Endpoint {
            address: "hop-alpha.example".into(),
            port: 2222,
            user: "jump".into(),
            auth: Auth::Agent,
            key_path: String::new(),
        };
        let second = Endpoint {
            address: "::1".into(),
            auth: Auth::IdentityFile,
            key_path: "~/.ssh/work key".into(),
            ..hop.clone()
        };
        let (profile, aliases) = jump_profile(&[hop.clone(), second]).unwrap().unwrap();
        assert_eq!(aliases, "oshell-hop-0,oshell-hop-1");
        let rules = std::fs::read_to_string(&profile).unwrap();
        assert_eq!(rules.matches("StrictHostKeyChecking yes").count(), 2);
        assert_eq!(rules.matches("BatchMode yes").count(), 2);
        assert!(rules.contains("Host oshell-hop-1\n  HostName ::1"));
        assert!(rules.contains("IdentityFile \"~/.ssh/work key\""));
        hop.auth = Auth::Password;
        assert!(!validate_hop(&hop));
        assert!(jump_profile(&[hop.clone()]).is_err());
        hop.auth = Auth::Agent;
        hop.address = "host\nMatch all".into();
        assert!(jump_profile(&[hop]).is_err());
        assert!(jump_profile(&[]).unwrap().is_none());
    }

    #[test]
    fn recognizes_authentication_success_from_openssh_8_and_9() {
        assert!(authenticated_line(
            "debug1: Authentication succeeded (publickey)."
        ));
        assert!(authenticated_line(
            "Authenticated to localhost ([::1]:22) using \"publickey\"."
        ));
        assert!(!authenticated_line("debug1: Server accepts key: /tmp/key"));
        assert!(!authenticated_line(
            "debug1: Remote: Authentication succeeded (publickey)."
        ));
    }
}
