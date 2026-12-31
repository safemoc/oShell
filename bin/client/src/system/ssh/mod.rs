mod askpass;
mod proxy;
mod route;

use std::{collections::HashMap, fs, io, process::Stdio, time::Duration};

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
pub(crate) use askpass::{Prompt, PromptKind};
pub(crate) use route::{DraftSecrets, Hop, InlineHop, MAX_HOPS, Proxy, ProxyKind, Route};

pub(crate) fn helper() -> Option<io::Result<()>> {
    route::helper().or_else(askpass::helper)
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Endpoint {
    pub(crate) address: String,
    pub(crate) port: u16,
    pub(crate) user: String,
    pub(crate) auth: Auth,
    pub(crate) key_path: String,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum HostSystem {
    #[default]
    Unknown,
    Linux,
    Ubuntu,
    Debian,
    Centos,
    Fedora,
    Rhel,
    Rocky,
    AlmaLinux,
    Arch,
    Alpine,
    OpenSuse,
    Kali,
    Windows,
    Macos,
    FreeBsd,
    #[serde(other)]
    Other,
}

impl HostSystem {
    pub(crate) fn local() -> Self {
        static SYSTEM: std::sync::OnceLock<HostSystem> = std::sync::OnceLock::new();
        *SYSTEM.get_or_init(|| {
            if cfg!(target_os = "linux") {
                std::fs::read_to_string("/etc/os-release")
                    .or_else(|_| std::fs::read_to_string("/usr/lib/os-release"))
                    .map(|r| Self::from_os_release(&r))
                    .unwrap_or(Self::Linux)
            } else if cfg!(windows) {
                Self::Windows
            } else if cfg!(target_os = "macos") {
                Self::Macos
            } else if cfg!(target_os = "freebsd") {
                Self::FreeBsd
            } else {
                Self::Other
            }
        })
    }
    pub(crate) fn from_kernel(kernel: &str) -> Self {
        match kernel.trim().to_ascii_lowercase().as_str() {
            "linux" => Self::Linux,
            "darwin" => Self::Macos,
            "windows" => Self::Windows,
            "freebsd" => Self::FreeBsd,
            "openbsd" | "netbsd" | "dragonfly" | "sunos" | "aix" => Self::Other,
            value
                if value.starts_with("mingw")
                    || value.starts_with("msys")
                    || value.starts_with("cygwin") =>
            {
                Self::Windows
            }
            _ => Self::Unknown,
        }
    }

    pub(crate) fn from_linux_id(id: &str) -> Self {
        match id
            .trim()
            .trim_matches(['"', '\''])
            .to_ascii_lowercase()
            .as_str()
        {
            "ubuntu" => Self::Ubuntu,
            "debian" => Self::Debian,
            "centos" => Self::Centos,
            "fedora" => Self::Fedora,
            "rhel" => Self::Rhel,
            "rocky" => Self::Rocky,
            "almalinux" => Self::AlmaLinux,
            "arch" => Self::Arch,
            "alpine" => Self::Alpine,
            "opensuse" | "opensuse-leap" | "opensuse-tumbleweed" | "sles" | "sled" => {
                Self::OpenSuse
            }
            "kali" => Self::Kali,
            _ => Self::Linux,
        }
    }

    pub(crate) fn from_os_release(report: &str) -> Self {
        report
            .lines()
            .find_map(|line| line.trim().strip_prefix("ID="))
            .map(Self::from_linux_id)
            .unwrap_or(Self::Linux)
    }

    // The private OSC startup report contains only a kernel name and distro ID.
    pub(crate) fn from_login_marker(value: &str) -> Self {
        let Some((kernel, distro)) = value.split_once(':') else {
            return Self::Unknown;
        };
        let system = Self::from_kernel(kernel);
        if system == Self::Linux {
            Self::from_linux_id(distro)
        } else {
            system
        }
    }

    /// Advisory fallback for native OpenSSH clients without multiplexing.
    /// Only an explicit Windows server banner is conclusive; generic banners
    /// cannot identify the platform. The real probe/OSC report takes precedence.
    fn from_server_banner(log: &str) -> Self {
        log.lines()
            .filter_map(|line| {
                line.split_once("remote software version ")
                    .map(|(_, version)| version)
            })
            .find_map(|version| {
                version
                    .starts_with("OpenSSH_for_Windows")
                    .then_some(Self::Windows)
            })
            .unwrap_or(Self::Unknown)
    }

    pub(crate) fn storage_id(self) -> &'static str {
        match self {
            Self::Unknown => "unknown",
            Self::Linux => "linux",
            Self::Ubuntu => "ubuntu",
            Self::Debian => "debian",
            Self::Centos => "centos",
            Self::Fedora => "fedora",
            Self::Rhel => "rhel",
            Self::Rocky => "rocky",
            Self::AlmaLinux => "alma_linux",
            Self::Arch => "arch",
            Self::Alpine => "alpine",
            Self::OpenSuse => "open_suse",
            Self::Kali => "kali",
            Self::Windows => "windows",
            Self::Macos => "macos",
            Self::FreeBsd => "free_bsd",
            Self::Other => "other",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct HostHardware {
    pub(crate) kernel: Option<String>,
    pub(crate) logical_cores: Option<u64>,
    pub(crate) memory_bytes: Option<u64>,
    pub(crate) disk_bytes: Option<u64>,
}
impl HostHardware {
    pub(crate) fn merge(&mut self, incoming: Self) {
        if incoming.kernel.is_some() {
            self.kernel = incoming.kernel;
        }
        if incoming.logical_cores.is_some() {
            self.logical_cores = incoming.logical_cores;
        }
        if incoming.memory_bytes.is_some() {
            self.memory_bytes = incoming.memory_bytes;
        }
        if incoming.disk_bytes.is_some() {
            self.disk_bytes = incoming.disk_bytes;
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct HostOptions {
    pub(crate) system: HostSystem,
    pub(crate) hardware: HostHardware,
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
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) inline_hops: Vec<InlineHop>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) proxy: Option<Proxy>,
}

impl Default for HostOptions {
    fn default() -> Self {
        Self {
            system: HostSystem::Unknown,
            hardware: HostHardware::default(),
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
            inline_hops: Vec::new(),
            proxy: None,
        }
    }
}

impl HostOptions {
    pub(crate) fn portable(&self) -> Self {
        let mut options = self.clone();
        for inline in &mut options.inline_hops {
            inline.hop.secret_id = None;
            if inline.hop.endpoint.auth == Auth::IdentityFile {
                inline.hop.endpoint.key_path = super::credentials::identity::DRAFT_IDENTITY.into();
            }
        }
        if let Some(proxy) = &mut options.proxy {
            proxy.secret_id = None;
        }
        options
    }

    pub(crate) fn restore_route_credentials(&mut self, previous: &Self) {
        let portable = previous.portable();
        for entry in &mut self.inline_hops {
            if let Some((index, _)) = portable
                .inline_hops
                .iter()
                .enumerate()
                .find(|(_, old)| old.hop.endpoint == entry.hop.endpoint)
            {
                entry.hop = previous.inline_hops[index].hop.clone();
            }
        }
        if self.proxy == portable.proxy {
            self.proxy = previous.proxy.clone();
        }
    }

    pub(crate) fn valid_route(&self, saved_count: usize) -> bool {
        let count = saved_count + self.inline_hops.len();
        count <= MAX_HOPS
            && self
                .inline_hops
                .windows(2)
                .all(|pair| pair[0].position < pair[1].position)
            && self.inline_hops.iter().all(|entry| {
                entry.position < count
                    && entry.hop.inline
                    && matches!(entry.hop.endpoint.auth, Auth::Password | Auth::IdentityFile)
                    && !entry.hop.endpoint.user.is_empty()
                    && validate_hop(&entry.hop.endpoint)
            })
            && self
                .proxy
                .as_ref()
                .is_none_or(|proxy| count == 0 && proxy.valid())
    }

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
    transport: route::Transport,
    _managed_keys: Vec<TempPath>,
    bridge: Option<Bridge>,
    pub(crate) pending: bool,
}

impl SshSession {
    pub(crate) fn open(
        id: u64,
        endpoint: &Endpoint,
        route: &Route,
        credential: Source,
        options: &HostOptions,
    ) -> io::Result<(Terminal, Self)> {
        let (args, environment, ssh) =
            Self::prepare(endpoint, route, credential, true, None, options)?;
        let terminal = terminal::open(id, "ssh".into(), args, environment)
            .inspect_err(|_| logging::record_ssh(Event::SshFailed, ssh.attempt))?;
        Ok((terminal, ssh))
    }

    fn prepare(
        endpoint: &Endpoint,
        route: &Route,
        credential: Source,
        interactive: bool,
        drafts: Option<(
            Option<&super::credentials::identity::PrivateKey>,
            &DraftSecrets,
        )>,
        options: &HostOptions,
    ) -> io::Result<(Vec<String>, HashMap<String, String>, Self)> {
        let mut managed_keys = Vec::new();
        let mut target = endpoint.clone();
        materialize(
            &mut target,
            drafts.and_then(|(key, _)| key),
            &mut managed_keys,
        )?;
        let endpoint = &target;
        let attempt = Uuid::new_v4();
        let trace = Builder::new()
            .prefix("oshell-ssh-")
            .tempfile_in(super::temporary_directory())?
            .into_temp_path();
        let bridge = Bridge::start(trace.to_path_buf(), endpoint, credential, attempt)?;
        let mut environment = HashMap::new();
        let mut send_env = Vec::new();
        for (key, value) in options.env_pairs() {
            if key.starts_with("OSHELL_SSH_") || key.starts_with("SSH_ASKPASS") {
                continue;
            }
            environment.insert(key.to_owned(), value.to_owned());
            if !send_env.iter().any(|existing: &String| existing == key) {
                send_env.push(key.to_owned());
            }
        }
        environment.extend(bridge.environment()?);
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
        let mut args = vec![
            "-v".into(),
            "-o".into(),
            format!(
                "ConnectTimeout={}",
                options.connect_timeout.clamp(1, 3600) + 120 * route.hops.len() as u32,
            ),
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
        let empty = DraftSecrets::default();
        let transport = route::Transport::prepare(
            endpoint,
            route,
            drafts.map_or(&empty, |(_, secrets)| secrets),
            options,
            attempt,
            &mut managed_keys,
            &mut args,
            &mut environment,
        )?;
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
        append_auth(&mut args, endpoint);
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
            } else if let Some(marker) = &prompt_marker {
                args.push(terminal::directory::login_command(marker));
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
                transport,
                _managed_keys: managed_keys,
                bridge: Some(bridge),
                pending: true,
            },
        ))
    }

    pub(crate) fn monitor_socket(&self) -> Option<std::path::PathBuf> {
        self.control.as_ref().map(|dir| dir.path().join("s"))
    }

    pub(crate) fn host_system_hint(&self) -> HostSystem {
        let log = fs::read(&self.trace).unwrap_or_default();
        let log = String::from_utf8_lossy(&log);
        if !log.lines().any(authenticated_line) {
            return HostSystem::Unknown;
        }
        HostSystem::from_server_banner(&log)
    }

    pub(crate) fn prompt_marker(&self) -> Option<&str> {
        self.prompt_marker.as_deref()
    }

    pub(crate) fn sftp_command(
        endpoint: &Endpoint,
        route: &Route,
        credential: Source,
    ) -> io::Result<(tokio::process::Command, Self)> {
        let (mut args, environment, session) = Self::prepare(
            endpoint,
            route,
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
        self.routed_prompt().map(|(_, prompt)| prompt)
    }

    fn routed_prompt(&self) -> Option<(Option<usize>, Prompt)> {
        for (index, hop) in self.transport.hops.iter().enumerate() {
            if let Some(mut prompt) = hop.bridge.as_ref().and_then(Bridge::next_prompt) {
                if let PromptKind::Input { text, .. } = &mut prompt.kind {
                    *text = format!("{} · {text}", hop.address);
                }
                return Some((Some(index), prompt));
            }
        }
        self.bridge
            .as_ref()?
            .next_prompt()
            .map(|prompt| (None, prompt))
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
            let (route_detail, hop) = self.route_failure();
            let detail = route_detail.unwrap_or_else(|| last_detail(&log));
            let (event, error) = if log.contains("REMOTE HOST IDENTIFICATION HAS CHANGED")
                || detail.contains("REMOTE HOST IDENTIFICATION HAS CHANGED")
            {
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
            ConnectionResult::Failed(
                hop.map_or(error.clone(), |address| format!("{address} · {error}")),
            )
        } else {
            return None;
        };
        self.pending = false;
        self.bridge = None;
        for hop in &mut self.transport.hops {
            hop.bridge = None;
        }
        Some(result)
    }

    fn route_failure(&self) -> (Option<String>, Option<String>) {
        if let Some(hop) = self
            .transport
            .hops
            .iter()
            .find(|hop| !hop.connected && !hop.authenticated())
        {
            if let Some(error) = &hop.local_error {
                return (Some(error.clone()), Some(hop.address.clone()));
            }
            let raw = fs::read(&hop.trace).unwrap_or_default();
            let raw = String::from_utf8_lossy(&raw);
            let detail = if raw.contains("REMOTE HOST IDENTIFICATION HAS CHANGED") {
                "REMOTE HOST IDENTIFICATION HAS CHANGED".into()
            } else {
                last_detail(&raw)
            };
            return (
                (!detail.is_empty()).then_some(detail),
                Some(hop.address.clone()),
            );
        }
        let detail = self
            .transport
            .proxy_trace
            .as_ref()
            .and_then(|trace| fs::read_to_string(trace).ok())
            .filter(|detail| !detail.is_empty());
        (detail, None)
    }
}

fn last_detail(log: &str) -> String {
    log.lines()
        .rev()
        .find(|line| !line.trim().is_empty() && !line.starts_with("debug1:"))
        .unwrap_or_default()
        .chars()
        .filter(|c| !c.is_control())
        .take(220)
        .collect()
}

fn append_auth(args: &mut Vec<String>, endpoint: &Endpoint) {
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
}

fn materialize(
    endpoint: &mut Endpoint,
    draft: Option<&super::credentials::identity::PrivateKey>,
    keys: &mut Vec<TempPath>,
) -> io::Result<()> {
    if endpoint.auth == Auth::IdentityFile
        && let Some(file) = super::credentials::identity::materialize(&endpoint.key_path, draft)?
    {
        endpoint.key_path = file
            .to_str()
            .ok_or_else(|| io::Error::other("临时私钥路径不可用"))?
            .to_owned();
        keys.push(file);
    }
    Ok(())
}

pub(crate) struct ConnectionTest {
    child: tokio::process::Child,
    ssh: SshSession,
    deadline: tokio::time::Instant,
    finished: Option<ConnectionResult>,
}

pub(crate) enum TestUpdate {
    Prompt(Option<usize>, Prompt),
    Hop(usize, bool),
    Finished(ConnectionResult),
}

impl ConnectionTest {
    pub(crate) fn open(
        endpoint: &Endpoint,
        route: &Route,
        credential: Source,
        draft_key: Option<&super::credentials::identity::PrivateKey>,
        route_drafts: &DraftSecrets,
        options: &HostOptions,
    ) -> io::Result<Self> {
        let (args, environment, ssh) = SshSession::prepare(
            endpoint,
            route,
            credential,
            false,
            Some((draft_key, route_drafts)),
            options,
        )?;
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
            finished: None,
        })
    }

    pub(crate) async fn next(&mut self) -> TestUpdate {
        if let Some(result) = self.finished.take() {
            return TestUpdate::Finished(result);
        }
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
            let timed_out = tokio::time::Instant::now() >= self.deadline;
            let mut pending_hop = None;
            if let Some((index, hop)) = self
                .ssh
                .transport
                .hops
                .iter_mut()
                .enumerate()
                .find(|(_, hop)| !hop.connected)
            {
                if hop.authenticated() {
                    hop.connected = true;
                    self.deadline = tokio::time::Instant::now() + Duration::from_secs(60);
                    return TestUpdate::Hop(index, true);
                }
                pending_hop = Some(index);
            }
            let result = self.ssh.observe(ended, false).or_else(|| {
                timed_out.then(|| {
                    logging::record_ssh(Event::SshTestTimedOut, self.ssh.attempt);
                    ConnectionResult::Failed("SSH 连接测试超时。".into())
                })
            });
            if let Some(result) = result {
                if let Some(index) = pending_hop
                    && matches!(result, ConnectionResult::Failed(_))
                {
                    self.finished = Some(result);
                    return TestUpdate::Hop(index, false);
                }
                return TestUpdate::Finished(result);
            }
            if let Some((index, prompt)) = self.ssh.routed_prompt() {
                self.deadline = tokio::time::Instant::now() + Duration::from_secs(120);
                return TestUpdate::Prompt(index, prompt);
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

pub(crate) fn validate_hop(endpoint: &Endpoint) -> bool {
    validate_jump_destination(endpoint)
        && (endpoint.auth != Auth::IdentityFile || !endpoint.key_path.is_empty())
}

impl Proxy {
    pub(crate) fn valid(&self) -> bool {
        validate_jump_destination(&Endpoint {
            address: self.address.clone(),
            port: self.port,
            user: String::new(),
            auth: Auth::Default,
            key_path: String::new(),
        }) && !self.user.chars().any(char::is_control)
            && match self.kind {
                ProxyKind::Socks5 => self.user.len() <= 255,
                ProxyKind::Http => !self.user.contains(':'),
            }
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
