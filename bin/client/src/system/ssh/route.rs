use serde::{Deserialize, Serialize};
use std::{collections::HashMap, env, fs, io, process::Command};
use tempfile::{Builder, TempPath};
use uuid::Uuid;

use super::{Endpoint, HostOptions, append_auth, askpass::Bridge, authenticated_line};
use crate::system::credentials::{Secret, Source, identity::PrivateKey};

pub(crate) const MAX_HOPS: usize = 6;
const ROUTE: &str = "OSHELL_SSH_ROUTE";
const HELPER_ARG: &str = "--oshell-ssh-route";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Hop {
    pub(crate) endpoint: Endpoint,
    pub(crate) secret_id: Option<String>,
    pub(crate) inline: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum ProxyKind {
    #[default]
    Socks5,
    Http,
}

impl std::fmt::Display for ProxyKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Socks5 => "SOCKS5",
            Self::Http => "HTTP",
        })
    }
}

impl ProxyKind {
    pub(crate) fn port(self) -> u16 {
        match self {
            Self::Socks5 => 1080,
            Self::Http => 8080,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Proxy {
    pub(crate) kind: ProxyKind,
    pub(crate) address: String,
    pub(crate) port: u16,
    pub(crate) user: String,
    pub(crate) secret_id: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Route {
    pub(crate) hops: Vec<Hop>,
    pub(crate) proxy: Option<Proxy>,
}

impl Route {
    pub(crate) fn is_direct(&self) -> bool {
        self.hops.is_empty() && self.proxy.is_none()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct InlineHop {
    pub(crate) position: usize,
    pub(crate) hop: Hop,
}

#[derive(Default)]
pub(crate) struct DraftSecrets {
    pub(crate) hops: Vec<Option<(Secret, Option<PrivateKey>)>>,
    pub(crate) proxy: Secret,
}

pub(super) struct HopSession {
    pub(super) trace: TempPath,
    pub(super) bridge: Option<Bridge>,
    pub(super) address: String,
    pub(super) connected: bool,
    pub(super) local_error: Option<String>,
}

impl HopSession {
    pub(super) fn authenticated(&self) -> bool {
        let log = fs::read(&self.trace).unwrap_or_default();
        String::from_utf8_lossy(&log)
            .lines()
            .any(authenticated_line)
    }
}

#[derive(Serialize, Deserialize)]
enum Step {
    Ssh {
        args: Vec<String>,
        environment: HashMap<String, String>,
    },
    Proxy(super::proxy::Transport),
}

#[derive(Default)]
pub(super) struct Transport {
    pub(super) hops: Vec<HopSession>,
    pub(super) proxy_trace: Option<TempPath>,
    _proxy_secret: Option<super::proxy::SecretServer>,
    _config: Option<TempPath>,
}

impl Transport {
    pub(super) fn prepare(
        endpoint: &Endpoint,
        route: &Route,
        drafts: &DraftSecrets,
        options: &HostOptions,
        attempt: Uuid,
        managed_keys: &mut Vec<TempPath>,
        args: &mut Vec<String>,
        environment: &mut HashMap<String, String>,
    ) -> io::Result<Self> {
        if route.is_direct() {
            return Ok(Self::default());
        }
        if route.hops.len() > MAX_HOPS
            || !super::validate_jump_destination(endpoint)
            || route
                .hops
                .iter()
                .any(|hop| !super::validate_hop(&hop.endpoint))
            || (route.proxy.is_some() && !route.hops.is_empty())
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "连接链路配置无效。",
            ));
        }
        // An explicit route must not pick up ProxyCommand or other routing from ssh_config.
        let config = temporary("oshell-route-")?;
        let config_path = config.to_string_lossy().into_owned();
        let mut transport = Self {
            _config: Some(config),
            ..Self::default()
        };
        let mut steps = Vec::new();
        let timeout = options.connect_timeout.clamp(1, 3600);
        if let Some(proxy) = &route.proxy {
            let trace = temporary("oshell-proxy-")?;
            let secret = if drafts.proxy.expose().is_empty() {
                saved_source(proxy.secret_id.as_ref())
            } else {
                Source::Supplied(drafts.proxy.clone())
            };
            let (server, access) = super::proxy::SecretServer::start(secret)?;
            steps.push(Step::Proxy(super::proxy::Transport {
                kind: proxy.kind,
                address: proxy.address.clone(),
                port: proxy.port,
                user: proxy.user.clone(),
                target: endpoint.address.clone(),
                target_port: endpoint.port,
                timeout,
                trace: trace.to_path_buf(),
                credential: access,
            }));
            transport.proxy_trace = Some(trace);
            transport._proxy_secret = Some(server);
        }
        for (index, hop) in route.hops.iter().enumerate() {
            let destination = route
                .hops
                .get(index + 1)
                .map_or(endpoint, |next| &next.endpoint);
            let trace = temporary("oshell-hop-")?;
            let mut ep = hop.endpoint.clone();
            let draft = drafts.hops.get(index).and_then(Option::as_ref);
            let key = draft.and_then(|(_, key)| key.as_ref());
            let local_error = super::materialize(&mut ep, key, managed_keys)
                .err()
                .map(|error| error.to_string());
            let mut session = HopSession {
                trace,
                bridge: None,
                address: ep.address.clone(),
                connected: false,
                local_error,
            };
            let mut hop_args = vec![
                "-F".into(),
                config_path.clone(),
                "-v".into(),
                "-E".into(),
                session.trace.to_string_lossy().into_owned(),
                "-S".into(),
                "none".into(),
                "-o".into(),
                "ForwardAgent=no".into(),
                "-o".into(),
                "FingerprintHash=sha256".into(),
                "-o".into(),
                format!("ConnectTimeout={}", timeout + 120 * index as u32),
                "-o".into(),
                format!("BatchMode={}", if hop.inline { "no" } else { "yes" }),
                "-o".into(),
                format!(
                    "StrictHostKeyChecking={}",
                    if hop.inline { "ask" } else { "yes" }
                ),
                "-o".into(),
                "NumberOfPasswordPrompts=1".into(),
                "-p".into(),
                ep.port.to_string(),
                "-W".into(),
                format!("[{}]:{}", destination.address, destination.port),
            ];
            if let Some(previous) = index.checked_sub(1) {
                append_proxy_command(&mut hop_args, previous)?;
            }
            if !ep.user.is_empty() {
                hop_args.extend(["-l".into(), ep.user.clone()]);
            }
            if !hop.inline {
                hop_args.extend(["-o".into(), "PreferredAuthentications=publickey".into()]);
            }
            if session.local_error.is_some() {
                hop_args.extend([
                    "-o".into(),
                    "PreferredAuthentications=publickey".into(),
                    "-o".into(),
                    "PubkeyAuthentication=no".into(),
                ]);
            } else {
                append_auth(&mut hop_args, &ep);
            }
            hop_args.extend(["--".into(), ep.address.clone()]);

            let mut hop_environment = HashMap::new();
            if hop.inline {
                let source = draft
                    .filter(|(secret, _)| !secret.expose().is_empty())
                    .map_or_else(
                        || saved_source(hop.secret_id.as_ref()),
                        |(secret, _)| Source::Supplied(secret.clone()),
                    );
                let bridge = Bridge::start(session.trace.to_path_buf(), &ep, source, attempt)?;
                hop_environment = bridge.environment()?;
                session.bridge = Some(bridge);
            }
            steps.push(Step::Ssh {
                args: hop_args,
                environment: hop_environment,
            });
            transport.hops.push(session);
        }
        args.extend(["-F".into(), config_path]);
        append_proxy_command(args, steps.len() - 1)?;
        environment.insert(
            ROUTE.into(),
            serde_json::to_string(&steps).map_err(io::Error::other)?,
        );
        Ok(transport)
    }
}

fn saved_source(id: Option<&String>) -> Source {
    id.cloned().map_or(Source::Prompt, Source::Saved)
}

fn temporary(prefix: &str) -> io::Result<TempPath> {
    Ok(Builder::new()
        .prefix(prefix)
        .tempfile_in(crate::system::temporary_directory())?
        .into_temp_path())
}

fn append_proxy_command(args: &mut Vec<String>, index: usize) -> io::Result<()> {
    let executable = env::current_exe()?;
    let executable = executable
        .to_str()
        .ok_or_else(|| io::Error::other("应用路径不是有效的 Unicode"))?;
    // SSH expands percent sequences before passing ProxyCommand to the shell.
    let executable = executable.replace('%', "%%");
    let quoted = if cfg!(windows) {
        if executable.contains('"') {
            return Err(io::Error::other("应用路径无法用于 SSH 转发"));
        }
        format!("\"{executable}\"")
    } else {
        format!("'{}'", executable.replace('\'', "'\\''"))
    };
    args.extend([
        "-o".into(),
        format!("ProxyCommand={quoted} {HELPER_ARG} {index}"),
    ]);
    Ok(())
}

pub(super) fn helper() -> Option<io::Result<()>> {
    let mut args = env::args_os().skip(1);
    if args.next()?.to_str()? != HELPER_ARG {
        return None;
    }
    Some((|| {
        let index = args
            .next()
            .and_then(|value| value.to_str()?.parse::<usize>().ok())
            .ok_or_else(|| io::Error::other("invalid SSH route index"))?;
        let plan = env::var(ROUTE).map_err(io::Error::other)?;
        let steps: Vec<Step> = serde_json::from_str(&plan).map_err(io::Error::other)?;
        match steps
            .into_iter()
            .nth(index)
            .ok_or_else(|| io::Error::other("missing SSH route step"))?
        {
            Step::Proxy(transport) => transport.run(),
            Step::Ssh { args, environment } => {
                let mut ssh = Command::new("ssh");
                ssh.args(args).envs(environment);
                #[cfg(unix)]
                {
                    use std::os::unix::process::CommandExt;
                    Err(ssh.exec())
                }
                #[cfg(not(unix))]
                {
                    #[cfg(windows)]
                    {
                        use std::os::windows::process::CommandExt;
                        ssh.creation_flags(0x08000000);
                    }
                    ssh.status()?
                        .success()
                        .then_some(())
                        .ok_or_else(|| io::Error::other("SSH hop exited"))
                }
            }
        }
    })())
}
