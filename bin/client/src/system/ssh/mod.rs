mod askpass;

use std::{fs, io};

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
    bridge: Option<Bridge>,
    pub(crate) pending: bool,
}

impl SshSession {
    pub(crate) fn open(
        id: u64,
        endpoint: &Endpoint,
        test: bool,
        credential: Source,
    ) -> io::Result<(Terminal, Self)> {
        let trace = Builder::new()
            .prefix("oshell-ssh-")
            .tempfile()?
            .into_temp_path();
        let bridge = Bridge::start(trace.to_path_buf(), credential)?;
        let control = (cfg!(unix) && !test)
            .then(|| Builder::new().prefix("os-mux-").tempdir().ok())
            .flatten()
            .filter(|dir| dir.path().join("s").as_os_str().len() <= 75);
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

fn authenticated_line(line: &str) -> bool {
    // Both messages are emitted only after SSH2_MSG_USERAUTH_SUCCESS.
    (line.starts_with("Authenticated to ") && line.contains(" using \"") && line.ends_with("\"."))
        || (line.starts_with("debug1: Authentication succeeded (") && line.ends_with(")."))
}

#[cfg(test)]
mod tests {
    use super::authenticated_line;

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
