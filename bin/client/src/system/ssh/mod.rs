mod askpass;

use std::{
    collections::HashMap,
    fs,
    io::{self, Write},
    process::Stdio,
    time::Duration,
};

use iced_term::Terminal;
use serde::{Deserialize, Serialize};
use tempfile::{Builder, TempDir, TempPath};
use uuid::Uuid;

use super::{
    credentials::Source,
    logging::{self, Event},
    terminal,
};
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct HostOptions {
    pub(crate) connect_timeout: u32,
    pub(crate) auth_timeout: u32,
    pub(crate) idle_timeout: u32,
    pub(crate) keepalive: bool,
    pub(crate) keepalive_interval: u32,
    pub(crate) keepalive_count: u32,
    pub(crate) encoding: String,
    pub(crate) backspace: String,
    pub(crate) term_type: String,
    pub(crate) x11_forward: bool,
    pub(crate) startup_command: String,
    pub(crate) env: String,
}

impl Default for HostOptions {
    fn default() -> Self {
        Self {
            connect_timeout: 15,
            auth_timeout: 30,
            idle_timeout: 0,
            keepalive: true,
            keepalive_interval: 30,
            keepalive_count: 3,
            encoding: "UTF-8".into(),
            backspace: "DEL".into(),
            term_type: "xterm-256color".into(),
            x11_forward: false,
            startup_command: String::new(),
            env: String::new(),
        }
    }
}

impl HostOptions {
    fn env_pairs(&self) -> impl Iterator<Item = (&str, &str)> {
        self.env.lines().filter_map(|line| {
            let (key, value) = line.trim().split_once('=')?;
            let key = key.trim();
            (!key.is_empty()
                && key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                && !key.starts_with(|c: char| c.is_ascii_digit()))
            .then_some((key, value))
        })
    }
}

#[derive(Debug, Clone)]
pub(crate) enum ConnectionResult {
    Connected,
    Failed(String),
    Cancelled,
}

pub(crate) struct SshSession {
    attempt: Uuid,
    trace: TempPath,
    control: Option<TempDir>,
    prompt_marker: Option<String>,
    _jump_config: Option<TempPath>,
    _managed_keys: Vec<TempPath>,
    bridge: Option<Bridge>,
    pub(crate) pending: bool,
}

impl SshSession {
    pub(crate) fn open(
        id: u64,
        endpoint: &Endpoint,
        hops: &[Endpoint],
        credential: Source,
        options: &HostOptions,
    ) -> io::Result<(Terminal, Self)> {
        let (args, environment, ssh) =
            Self::prepare(endpoint, hops, credential, true, None, options)?;
        let terminal = terminal::open(id, "ssh".into(), args, environment)
            .inspect_err(|_| logging::record_ssh(Event::SshFailed, ssh.attempt))?;
        Ok((terminal, ssh))
    }

    fn prepare(
        endpoint: &Endpoint,
        hops: &[Endpoint],
        credential: Source,
        interactive: bool,
        draft_key: Option<&super::credentials::identity::PrivateKey>,
        options: &HostOptions,
    ) -> io::Result<(Vec<String>, HashMap<String, String>, Self)> {
        let mut managed_keys = Vec::new();
        let mut resolve = |ep: &Endpoint, draft| -> io::Result<Endpoint> {
            let mut ep = ep.clone();
            if ep.auth == Auth::IdentityFile {
                if let Some(file) = super::credentials::identity::materialize(&ep.key_path, draft)?
                {
                    ep.key_path = file
                        .to_str()
                        .ok_or_else(|| io::Error::other("临时私钥路径不可用"))?
                        .to_owned();
                    managed_keys.push(file);
                }
            }
            Ok(ep)
        };
        let target = resolve(endpoint, draft_key)?;
        let resolved_hops = hops
            .iter()
            .map(|hop| resolve(hop, None))
            .collect::<io::Result<Vec<_>>>()?;
        let endpoint = &target;
        let hops = resolved_hops.as_slice();
        let attempt = Uuid::new_v4();
        let trace = Builder::new()
            .prefix("oshell-ssh-")
            .tempfile_in(super::temporary_directory())?
            .into_temp_path();
        let bridge = Bridge::start(trace.to_path_buf(), endpoint, credential, attempt)?;
        let mut environment = bridge.environment()?;
        let mut send_env = Vec::new();
        for (key, value) in options.env_pairs() {
            environment.insert(key.to_owned(), value.to_owned());
            if !send_env.iter().any(|existing: &String| existing == key) {
                send_env.push(key.to_owned());
            }
        }
        let term_type = options.term_type.trim();
        environment.insert(
            "TERM".into(),
            if term_type.is_empty() {
                "xterm-256color".into()
            } else {
                term_type.to_owned()
            },
        );
        let prompt_marker = interactive.then(|| format!("oshell-ssh-prompt-{}", Uuid::new_v4()));
        if let Some(marker) = &prompt_marker {
            environment.insert("OSHELL_PROMPT_MARKER".into(), marker.clone());
        }
        let control = (cfg!(unix) && interactive)
            .then(|| {
                Builder::new()
                    .prefix("os-mux-")
                    .tempdir_in(super::temporary_directory())
                    .ok()
            })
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
            format!("ConnectTimeout={}", options.connect_timeout.clamp(1, 3600)),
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
        if options.keepalive {
            args.extend([
                "-o".into(),
                format!(
                    "ServerAliveInterval={}",
                    options.keepalive_interval.clamp(1, 3600)
                ),
                "-o".into(),
                format!(
                    "ServerAliveCountMax={}",
                    options.keepalive_count.clamp(1, 100)
                ),
            ]);
        } else {
            args.extend(["-o".into(), "ServerAliveInterval=0".into()]);
        }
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
                "-o".into(),
                "PasswordAuthentication=yes".into(),
                "-o".into(),
                "KbdInteractiveAuthentication=yes".into(),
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
        if interactive {
            args.push("-t".into());
            if options.x11_forward {
                args.push("-X".into());
            }
            if prompt_marker.is_some() && !send_env.iter().any(|key| key == "OSHELL_PROMPT_MARKER")
            {
                send_env.push("OSHELL_PROMPT_MARKER".into());
            }
        } else {
            args.extend([
                "-NT".into(),
                "-o".into(),
                "ClearAllForwardings=yes".into(),
                "-o".into(),
                "PermitLocalCommand=no".into(),
                "-o".into(),
                "ForkAfterAuthentication=no".into(),
            ]);
        }
        if !send_env.is_empty() {
            args.extend(["-o".into(), format!("SendEnv={}", send_env.join(" "))]);
        }
        args.extend(["--".into(), endpoint.address.clone()]);
        if interactive {
            let command = options.startup_command.trim();
            if !command.is_empty() {
                args.push(command.to_owned());
            }
        }
        logging::record_ssh(
            if interactive {
                Event::SshTerminalStarted
            } else {
                Event::SshTestStarted
            },
            attempt,
        );
        Ok((
            args,
            environment,
            Self {
                attempt,
                trace,
                control,
                prompt_marker,
                _jump_config: jump.map(|(path, _)| path),
                _managed_keys: managed_keys,
                bridge: Some(bridge),
                pending: true,
            },
        ))
    }

    pub(crate) fn monitor_socket(&self) -> Option<std::path::PathBuf> {
        self.control.as_ref().map(|dir| dir.path().join("s"))
    }

    pub(crate) fn prompt_marker(&self) -> Option<&str> {
        self.prompt_marker.as_deref()
    }

    pub(crate) fn sftp_command(
        endpoint: &Endpoint,
        hops: &[Endpoint],
        credential: Source,
    ) -> io::Result<(tokio::process::Command, Self)> {
        let (mut args, environment, session) = Self::prepare(
            endpoint,
            hops,
            credential,
            false,
            None,
            &HostOptions::default(),
        )?;
        let mode = args
            .iter()
            .position(|arg| arg == "-NT")
            .ok_or_else(|| io::Error::other("missing SSH mode"))?;
        args[mode] = "-T".into();
        let end = args
            .len()
            .checked_sub(2)
            .ok_or_else(|| io::Error::other("missing SSH host"))?;
        args.insert(end, "-s".into());
        args.push("sftp".into());
        let mut command = tokio::process::Command::new("ssh");
        command.args(args).envs(environment);
        #[cfg(windows)]
        command.creation_flags(0x08000000);
        Ok((command, session))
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
            logging::record_ssh(Event::SshConnected, self.attempt);
            ConnectionResult::Connected
        } else if cancelled {
            logging::record_ssh(Event::SshCancelled, self.attempt);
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
            let (event, error) = if log.contains("REMOTE HOST IDENTIFICATION HAS CHANGED") {
                (
                    Event::SshHostKeyFailed,
                    "SSH 主机指纹发生变化。请先核对服务器的新指纹。".to_owned(),
                )
            } else if detail.contains("Host key verification failed") {
                (
                    Event::SshHostKeyFailed,
                    format!("SSH 主机指纹校验未通过。{detail}"),
                )
            } else if detail.contains("Permission denied (") {
                (
                    Event::SshAuthDenied,
                    format!(
                        "SSH 认证未通过。请核对主机的用户名和认证方式，或在编辑主机中更新凭据。{detail}"
                    ),
                )
            } else if detail.is_empty() {
                (
                    Event::SshFailed,
                    "SSH 连接失败。请检查系统 OpenSSH 和连接配置。".to_owned(),
                )
            } else {
                (Event::SshFailed, format!("SSH 连接失败。{detail}"))
            };
            logging::record_ssh(event, self.attempt);
            ConnectionResult::Failed(error)
        } else {
            return None;
        };
        self.pending = false;
        self.bridge = None;
        Some(result)
    }
}

pub(crate) struct ConnectionTest {
    child: tokio::process::Child,
    ssh: SshSession,
    deadline: tokio::time::Instant,
}

pub(crate) enum TestUpdate {
    Prompt(Prompt),
    Finished(ConnectionResult),
}

impl ConnectionTest {
    pub(crate) fn open(
        endpoint: &Endpoint,
        hops: &[Endpoint],
        credential: Source,
        draft_key: Option<&super::credentials::identity::PrivateKey>,
        options: &HostOptions,
    ) -> io::Result<Self> {
        let (args, environment, ssh) =
            SshSession::prepare(endpoint, hops, credential, false, draft_key, options)?;
        let mut command = tokio::process::Command::new("ssh");
        command
            .args(args)
            .envs(environment)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        #[cfg(windows)]
        command.creation_flags(0x08000000); // CREATE_NO_WINDOW
        let child = command
            .spawn()
            .inspect_err(|_| logging::record_ssh(Event::SshFailed, ssh.attempt))?;
        Ok(Self {
            child,
            ssh,
            deadline: tokio::time::Instant::now() + Duration::from_secs(60),
        })
    }

    pub(crate) async fn next(&mut self) -> TestUpdate {
        loop {
            let ended = match self.child.try_wait() {
                Ok(status) => status.is_some(),
                Err(error) => {
                    logging::record_ssh(Event::SshFailed, self.ssh.attempt);
                    return TestUpdate::Finished(ConnectionResult::Failed(format!(
                        "无法读取 SSH 测试结果。{error}"
                    )));
                }
            };
            if let Some(result) = self.ssh.observe(ended, false) {
                return TestUpdate::Finished(result);
            }
            if tokio::time::Instant::now() >= self.deadline {
                logging::record_ssh(Event::SshTestTimedOut, self.ssh.attempt);
                return TestUpdate::Finished(ConnectionResult::Failed("SSH 连接测试超时。".into()));
            }
            if let Some(prompt) = self.ssh.next_prompt() {
                self.deadline = tokio::time::Instant::now() + Duration::from_secs(120);
                return TestUpdate::Prompt(prompt);
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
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
    let mut config = Builder::new()
        .prefix("oshell-jump-")
        .tempfile_in(super::temporary_directory())?;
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
