use super::save_keyring_secret;
use crate::system::{
    credentials::{
        self, Secret,
        identity::{self, PendingIdentity, PrivateKey},
    },
    ssh::{
        Auth, DraftSecrets, Endpoint, Hop, HostOptions, InlineHop, Proxy, ProxyKind, validate_hop,
        validate_jump_destination,
    },
    storage::hosts::Host,
};
use uuid::Uuid;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Mode {
    #[default]
    Direct,
    Ssh,
    Proxy,
}

#[derive(Debug, Clone, Default)]
pub(super) struct RouteDraft {
    pub(super) mode: Mode,
    pub(super) jumps: Vec<Jump>,
    pub(super) proxy: ProxyDraft,
}

#[derive(Debug, Clone)]
pub(super) enum Jump {
    Saved(i64),
    Inline(Box<HopDraft>),
}

#[derive(Debug, Clone)]
pub(super) struct HopDraft {
    pub(super) id: Uuid,
    pub(super) address: String,
    pub(super) port: String,
    pub(super) user: String,
    pub(super) auth: Auth,
    pub(super) password: Secret,
    pub(super) private_key: Option<PrivateKey>,
    pub(super) key_path: String,
    pub(super) secret_id: Option<String>,
}

impl Default for HopDraft {
    fn default() -> Self {
        Self {
            id: Uuid::new_v4(),
            address: String::new(),
            port: "22".into(),
            user: String::new(),
            auth: Auth::Password,
            password: Secret::default(),
            private_key: None,
            key_path: String::new(),
            secret_id: None,
        }
    }
}

#[derive(Debug, Clone)]
pub(super) struct ProxyDraft {
    pub(super) kind: ProxyKind,
    pub(super) address: String,
    pub(super) port: String,
    pub(super) user: String,
    pub(super) password: Secret,
    pub(super) secret_id: Option<String>,
}

impl Default for ProxyDraft {
    fn default() -> Self {
        Self {
            kind: ProxyKind::Socks5,
            address: String::new(),
            port: ProxyKind::Socks5.port().to_string(),
            user: String::new(),
            password: Secret::default(),
            secret_id: None,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub(super) enum RouteField {
    Address,
    Port,
    User,
}

pub(super) struct Prepared {
    pub(super) ids: Vec<i64>,
    pub(super) options: HostOptions,
    pub(super) secrets: DraftSecrets,
}

pub(super) struct PendingCredentials {
    secrets: Vec<String>,
    keys: Vec<PendingIdentity>,
}

impl PendingCredentials {
    pub(super) fn retain(mut self) {
        self.secrets.clear();
        for key in self.keys.drain(..) {
            key.retain();
        }
    }
}

impl Drop for PendingCredentials {
    fn drop(&mut self) {
        for secret in &self.secrets {
            let _ = credentials::remove(secret);
        }
    }
}

impl RouteDraft {
    pub(super) fn edit(host: &Host) -> Self {
        let mut jumps: Vec<_> = host.jump_ids.iter().copied().map(Jump::Saved).collect();
        for entry in &host.options.inline_hops {
            let hop = &entry.hop;
            jumps.insert(
                entry.position.min(jumps.len()),
                Jump::Inline(Box::new(HopDraft {
                    address: hop.endpoint.address.clone(),
                    port: hop.endpoint.port.to_string(),
                    user: hop.endpoint.user.clone(),
                    auth: hop.endpoint.auth,
                    key_path: if hop.endpoint.key_path == identity::DRAFT_IDENTITY {
                        String::new()
                    } else {
                        hop.endpoint.key_path.clone()
                    },
                    secret_id: hop.secret_id.clone(),
                    ..HopDraft::default()
                })),
            );
        }
        let mut draft = Self {
            mode: if jumps.is_empty() {
                Mode::Direct
            } else {
                Mode::Ssh
            },
            jumps,
            ..Self::default()
        };
        if let Some(proxy) = &host.options.proxy {
            draft.mode = Mode::Proxy;
            draft.proxy = ProxyDraft {
                kind: proxy.kind,
                address: proxy.address.clone(),
                port: proxy.port.to_string(),
                user: proxy.user.clone(),
                password: Secret::default(),
                secret_id: proxy.secret_id.clone(),
            };
        }
        draft
    }

    pub(super) fn inline_mut(&mut self, id: Uuid) -> Option<&mut HopDraft> {
        self.jumps.iter_mut().find_map(|jump| match jump {
            Jump::Inline(draft) if draft.id == id => Some(draft.as_mut()),
            _ => None,
        })
    }

    pub(super) fn prepare(&self, mut options: HostOptions) -> Result<Prepared, &'static str> {
        let mut ids = Vec::new();
        let mut secrets = DraftSecrets::default();
        match self.mode {
            Mode::Direct => {}
            Mode::Ssh => {
                if self.jumps.is_empty() {
                    return Err("请至少添加一台 SSH 跳板。");
                }
                for (position, jump) in self.jumps.iter().enumerate() {
                    match jump {
                        Jump::Saved(id) => {
                            ids.push(*id);
                            secrets.hops.push(None);
                        }
                        Jump::Inline(draft) => {
                            options.inline_hops.push(InlineHop {
                                position,
                                hop: draft.prepare()?,
                            });
                            secrets
                                .hops
                                .push(Some((draft.password.clone(), draft.private_key.clone())));
                        }
                    }
                }
            }
            Mode::Proxy => {
                options.proxy = Some(self.proxy.prepare()?);
                secrets.proxy = self.proxy.password.clone();
            }
        }
        Ok(Prepared {
            ids,
            options,
            secrets,
        })
    }
}

impl Prepared {
    pub(super) fn persist(&mut self) -> Result<PendingCredentials, String> {
        let mut pending = PendingCredentials {
            secrets: Vec::new(),
            keys: Vec::new(),
        };
        for entry in &mut self.options.inline_hops {
            let Some((password, key)) = &self.secrets.hops[entry.position] else {
                continue;
            };
            if entry.hop.endpoint.auth == Auth::IdentityFile
                && let Some(key) = key
            {
                let key = identity::save(key)
                    .map_err(|_| "无法安全保存私钥，请检查系统凭据库。".to_owned())?;
                entry.hop.endpoint.key_path = key.marker();
                pending.keys.push(key);
            }
            if entry.hop.endpoint.auth == Auth::Password && !password.expose().is_empty() {
                let id = save_keyring_secret(password)?;
                entry.hop.secret_id = Some(id.clone());
                pending.secrets.push(id);
            }
        }
        if let Some(proxy) = &mut self.options.proxy
            && !self.secrets.proxy.expose().is_empty()
        {
            let id = save_keyring_secret(&self.secrets.proxy)?;
            proxy.secret_id = Some(id.clone());
            pending.secrets.push(id);
        }
        Ok(pending)
    }
}

impl HopDraft {
    pub(super) fn edit(&mut self, field: RouteField, value: String) {
        match field {
            RouteField::Address => {
                self.address = value;
                self.secret_id = None;
            }
            RouteField::Port => {
                self.port = value;
                self.secret_id = None;
            }
            RouteField::User => {
                self.user = value;
                self.secret_id = None;
            }
        }
    }

    pub(super) fn set_auth(&mut self, auth: Auth) {
        if self.auth != auth {
            self.auth = auth;
            self.secret_id = None;
            self.password = Secret::default();
        }
    }

    fn prepare(&self) -> Result<Hop, &'static str> {
        let endpoint = Endpoint {
            address: address(&self.address),
            port: port(&self.port).ok_or("SSH 跳板端口必须为 1–65535。")?,
            user: self.user.trim().to_owned(),
            auth: self.auth,
            key_path: if self.auth == Auth::IdentityFile {
                if self.private_key.is_some() {
                    identity::DRAFT_IDENTITY.into()
                } else {
                    self.key_path.clone()
                }
            } else {
                String::new()
            },
        };
        if endpoint.user.is_empty() || !validate_jump_destination(&endpoint) {
            return Err("请输入有效的 SSH 跳板地址和用户名。");
        }
        if !validate_hop(&endpoint) {
            return Err("请选择 SSH 跳板的私钥文件。");
        }
        if self.auth == Auth::Password && !self.password.valid() {
            return Err("SSH 跳板密码格式无效。");
        }
        Ok(Hop {
            endpoint,
            secret_id: if self.auth == Auth::Password {
                self.secret_id.clone()
            } else {
                None
            },
            inline: true,
        })
    }
}

impl ProxyDraft {
    pub(super) fn edit(&mut self, field: RouteField, value: String) {
        match field {
            RouteField::Address => {
                self.address = value;
                self.secret_id = None;
            }
            RouteField::Port => {
                self.port = value;
                self.secret_id = None;
            }
            RouteField::User => {
                self.user = value;
                self.secret_id = None;
            }
        }
    }

    pub(super) fn set_kind(&mut self, kind: ProxyKind) {
        if self.kind != kind {
            if self.port == self.kind.port().to_string() {
                self.port = kind.port().to_string();
            }
            self.kind = kind;
            self.secret_id = None;
        }
    }

    fn prepare(&self) -> Result<Proxy, &'static str> {
        let proxy = Proxy {
            kind: self.kind,
            address: address(&self.address),
            port: port(&self.port).ok_or("代理端口必须为 1–65535。")?,
            user: self.user.trim().to_owned(),
            secret_id: self.secret_id.clone(),
        };
        if !proxy.valid() {
            return Err("请输入有效的代理地址和用户名。");
        }
        if !self.password.valid()
            || (proxy.kind == ProxyKind::Socks5 && self.password.expose().len() > 255)
        {
            return Err("代理密码格式无效。");
        }
        Ok(proxy)
    }
}

fn address(value: &str) -> String {
    let value = value.trim();
    value
        .strip_prefix('[')
        .and_then(|ip| ip.strip_suffix(']'))
        .unwrap_or(value)
        .to_owned()
}

fn port(value: &str) -> Option<u16> {
    value.trim().parse().ok().filter(|port| *port != 0)
}
