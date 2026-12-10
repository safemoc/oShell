use std::{
    collections::{HashMap, VecDeque},
    fs::OpenOptions,
    io::{self, IsTerminal, Write},
    net::IpAddr,
    path::Path,
    time::{Duration, Instant},
};

use hmac::{Hmac, Mac};
use opaque_ke::{
    ClientRegistration, ClientRegistrationFinishParameters, CredentialFinalization,
    CredentialRequest, ServerLogin, ServerLoginParameters, ServerRegistration, ServerSetup,
    argon2::Argon2, ciphersuite::CipherSuite,
};
use rand::{RngCore, rngs::OsRng};
use sha2::{Sha256, Sha512};
use zeroize::Zeroizing;

use super::{ApiError, B64, Challenge, Engine as _, Finish, Start, Startup, Verified};

pub(super) const CREDENTIAL_ID: &[u8] = b"oshell-cloud-sync-v1";
const MAX_IPS: usize = 4096;
const MAX_CHALLENGES: usize = 4096;
const TOKEN_DOMAIN: &[u8] = b"oshell-cloud-sync-bearer-v1\0";

pub(super) struct Suite;
impl CipherSuite for Suite {
    type OprfCs = opaque_ke::Ristretto255;
    type KeyExchange = opaque_ke::TripleDh<opaque_ke::Ristretto255, Sha512>;
    type Ksf = Argon2<'static>;
}

#[derive(Clone, Copy)]
pub(super) struct Policy {
    pub window: Duration,
    pub attempts: usize,
    pub ban: Duration,
    pub proof_ttl: Duration,
    pub token_ttl: Duration,
}

#[derive(Default)]
struct AttemptWindow {
    // A reserved slot counts until a matching proof succeeds. Wrong passwords
    // usually fail on the OPAQUE client before it can produce a finishing message.
    attempts: VecDeque<(Instant, [u8; 16])>,
    banned_until: Option<Instant>,
}

impl AttemptWindow {
    fn prune(&mut self, now: Instant, window: Duration) {
        while self
            .attempts
            .front()
            .is_some_and(|(start, _)| now.duration_since(*start) >= window)
        {
            self.attempts.pop_front();
        }
        if self.banned_until.is_some_and(|deadline| deadline <= now) {
            self.banned_until = None;
            self.attempts.clear();
        }
    }

    fn check(&self, now: Instant) -> Result<(), ApiError> {
        match self.banned_until {
            Some(deadline) if deadline > now => {
                let left = deadline.duration_since(now);
                Err(ApiError::RateLimited(
                    left.as_secs() + u64::from(left.subsec_nanos() != 0),
                ))
            }
            _ => Ok(()),
        }
    }
}

struct Pending {
    ip: IpAddr,
    expiration: Instant,
    login: ServerLogin<Suite>,
}

pub(super) struct Auth {
    policy: Policy,
    setup: ServerSetup<Suite>,
    registration: Zeroizing<Vec<u8>>,
    token_key: Zeroizing<[u8; 32]>,
    epoch: Instant,
    last_cleanup: Instant,
    ips: HashMap<IpAddr, AttemptWindow>,
    pending: HashMap<[u8; 16], Pending>,
}

impl Auth {
    pub(super) fn new(policy: Policy, setup: &str, registration: &str) -> Startup<Self> {
        let setup_bytes = Zeroizing::new(B64.decode(setup).map_err(|_| "Invalid OPAQUE setup")?);
        let setup = ServerSetup::deserialize(&setup_bytes).map_err(|_| "Invalid OPAQUE setup")?;
        let registration = Zeroizing::new(
            B64.decode(registration)
                .map_err(|_| "Invalid OPAQUE registration")?,
        );
        ServerRegistration::<Suite>::deserialize(&registration)
            .map_err(|_| "Invalid OPAQUE registration")?;
        let mut token_key = Zeroizing::new([0; 32]);
        OsRng
            .try_fill_bytes(token_key.as_mut())
            .map_err(|_| "Operating system randomness unavailable")?;
        let now = Instant::now();
        Ok(Self {
            policy,
            setup,
            registration,
            token_key,
            epoch: now,
            last_cleanup: now,
            ips: HashMap::new(),
            pending: HashMap::new(),
        })
    }

    fn cleanup(&mut self, now: Instant) {
        if now.duration_since(self.last_cleanup) >= Duration::from_secs(1) {
            self.pending.retain(|_, pending| pending.expiration > now);
            self.ips.retain(|_, attempts| {
                attempts.prune(now, self.policy.window);
                attempts.banned_until.is_some() || !attempts.attempts.is_empty()
            });
            self.last_cleanup = now;
        }
    }

    fn reserve(&mut self, ip: IpAddr, id: [u8; 16], now: Instant) -> Result<(), ApiError> {
        self.cleanup(now);
        if self.ips.len() >= MAX_IPS && !self.ips.contains_key(&ip) {
            return Err(ApiError::Busy);
        }
        let attempts = self.ips.entry(ip).or_default();
        attempts.prune(now, self.policy.window);
        attempts.check(now)?;
        if attempts.attempts.len() >= self.policy.attempts {
            attempts.banned_until = Some(now + self.policy.ban);
            self.pending.retain(|_, challenge| challenge.ip != ip);
            return attempts.check(now);
        }
        attempts.attempts.push_back((now, id));
        Ok(())
    }

    fn id() -> Result<[u8; 16], ApiError> {
        let mut id = [0; 16];
        OsRng.try_fill_bytes(&mut id).map_err(|_| ApiError::Busy)?;
        Ok(id)
    }

    pub(super) fn start(&mut self, ip: IpAddr, body: Option<Start>) -> Result<Challenge, ApiError> {
        let now = Instant::now();
        let id = loop {
            let id = Self::id()?;
            if !self.pending.contains_key(&id) {
                break id;
            }
        };
        self.reserve(ip, id, now)?;
        if self.pending.len() >= MAX_CHALLENGES {
            return Err(ApiError::Busy);
        }
        let raw = body
            .and_then(|body| B64.decode(body.request).ok())
            .ok_or(ApiError::BadRequest)?;
        let request = CredentialRequest::deserialize(&raw).map_err(|_| ApiError::AuthFailed)?;
        let record =
            ServerRegistration::deserialize(&self.registration).map_err(|_| ApiError::Internal)?;
        let result = ServerLogin::start(
            &mut OsRng,
            &self.setup,
            Some(record),
            request,
            CREDENTIAL_ID,
            ServerLoginParameters::default(),
        )
        .map_err(|_| ApiError::AuthFailed)?;
        let response = B64.encode(result.message.serialize());
        self.pending.insert(
            id,
            Pending {
                ip,
                expiration: now + self.policy.proof_ttl,
                login: result.state,
            },
        );
        Ok(Challenge {
            id: B64.encode(id),
            response,
        })
    }

    pub(super) fn finish(
        &mut self,
        ip: IpAddr,
        body: Option<Finish>,
    ) -> Result<Verified, ApiError> {
        let now = Instant::now();
        self.cleanup(now);
        if let Some(window) = self.ips.get_mut(&ip) {
            window.prune(now, self.policy.window);
            window.check(now)?;
        }
        let parsed = body.and_then(|body| {
            let id = <[u8; 16]>::try_from(B64.decode(body.id).ok()?).ok()?;
            Some((id, body.request))
        });
        if let Some((id, request)) = parsed
            && self
                .pending
                .get(&id)
                .is_some_and(|pending| pending.ip == ip && pending.expiration > now)
        {
            let pending = self.pending.remove(&id).ok_or(ApiError::AuthFailed)?;
            let request = B64.decode(request).map_err(|_| ApiError::AuthFailed)?;
            let finalization =
                CredentialFinalization::deserialize(&request).map_err(|_| ApiError::AuthFailed)?;
            pending
                .login
                .finish(finalization, ServerLoginParameters::default())
                .map_err(|_| ApiError::AuthFailed)?;
            if let Some(window) = self.ips.get_mut(&ip) {
                window.attempts.retain(|(_, reserved)| reserved != &id);
                if window.attempts.is_empty() {
                    self.ips.remove(&ip);
                }
            }
            return self.issue(ip, now).map(|token| Verified { token });
        }
        // An unknown, expired, or unbound challenge has no reservation on this
        // connection; count it independently without consuming another IP's proof.
        self.reserve(ip, Self::id()?, now)?;
        Err(ApiError::AuthFailed)
    }

    fn token_mac(&self, ip: IpAddr, payload: &[u8]) -> Hmac<Sha256> {
        let mut mac = <Hmac<Sha256> as Mac>::new_from_slice(self.token_key.as_ref())
            .expect("fixed length HMAC key");
        mac.update(TOKEN_DOMAIN);
        match ip {
            IpAddr::V4(ip) => {
                mac.update(&[4]);
                mac.update(&ip.octets());
            }
            IpAddr::V6(ip) => {
                mac.update(&[6]);
                mac.update(&ip.octets());
            }
        }
        mac.update(payload);
        mac
    }

    fn issue(&self, ip: IpAddr, now: Instant) -> Result<String, ApiError> {
        let expiration = now.duration_since(self.epoch).as_secs() + self.policy.token_ttl.as_secs();
        let mut bytes = [0; 56];
        bytes[..8].copy_from_slice(&expiration.to_be_bytes());
        bytes[8..24].copy_from_slice(&Self::id()?);
        let tag = self.token_mac(ip, &bytes[..24]).finalize().into_bytes();
        bytes[24..].copy_from_slice(&tag);
        Ok(B64.encode(bytes))
    }

    pub(super) fn verify(&self, ip: IpAddr, token: &str) -> Result<(), ApiError> {
        if let Some(attempts) = self.ips.get(&ip) {
            attempts.check(Instant::now())?;
        }
        if token.len() != 75 {
            return Err(ApiError::AuthFailed);
        }
        let raw = B64.decode(token).map_err(|_| ApiError::AuthFailed)?;
        let bytes = <[u8; 56]>::try_from(raw).map_err(|_| ApiError::AuthFailed)?;
        self.token_mac(ip, &bytes[..24])
            .verify_slice(&bytes[24..])
            .map_err(|_| ApiError::AuthFailed)?;
        let expiry = u64::from_be_bytes(bytes[..8].try_into().map_err(|_| ApiError::AuthFailed)?);
        if self.epoch.elapsed().as_secs() >= expiry {
            return Err(ApiError::AuthFailed);
        }
        Ok(())
    }
}

pub(super) fn register(secret: &[u8]) -> Startup<(String, String)> {
    let mut rng = OsRng;
    let server = ServerSetup::<Suite>::new(&mut rng);
    let client =
        ClientRegistration::start(&mut rng, secret).map_err(|_| "OPAQUE registration failed")?;
    let response = ServerRegistration::start(&server, client.message, CREDENTIAL_ID)
        .map_err(|_| "OPAQUE registration failed")?;
    let result = client
        .state
        .finish(
            &mut rng,
            secret,
            response.message,
            ClientRegistrationFinishParameters::default(),
        )
        .map_err(|_| "OPAQUE registration failed")?;
    let record = ServerRegistration::finish(result.message);
    Ok((
        B64.encode(server.serialize()),
        B64.encode(record.serialize()),
    ))
}

pub fn provision(path: &Path) -> Startup<()> {
    if !io::stdin().is_terminal() || !io::stderr().is_terminal() {
        return Err("Run provisioning in an interactive terminal");
    }
    let passphrase = Zeroizing::new(
        rpassword::prompt_password("Sync passphrase: ")
            .map_err(|_| "Could not read the passphrase")?,
    );
    if passphrase.chars().count() < 6 || passphrase.len() > 1024 || passphrase.trim().is_empty() {
        return Err("Use at least 6 characters (at most 1024 UTF-8 bytes) and not only whitespace");
    }
    let repeated = Zeroizing::new(
        rpassword::prompt_password("Repeat sync passphrase: ")
            .map_err(|_| "Could not read the passphrase confirmation")?,
    );
    if *passphrase != *repeated {
        return Err("Passphrases do not match");
    }
    let (setup, record) = register(passphrase.as_bytes())?;
    let setup = Zeroizing::new(setup);
    let record = Zeroizing::new(record);
    let mut options = OpenOptions::new();
    options.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options
        .open(path)
        .map_err(|_| "Could not create new ENV file (will not overwrite)")?;
    writeln!(
        file,
        "OSHELL_SYNC_OPAQUE_SETUP={}\nOSHELL_SYNC_OPAQUE_RECORD={}",
        setup.as_str(),
        record.as_str()
    )
    .and_then(|_| file.sync_all())
    .map_err(|_| "Could not write the ENV file; remove the incomplete file before retrying")?;
    eprintln!("Created sync ENV file. Keep it private and outside source control.");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_expiry_and_ban_expiry() {
        let now = Instant::now();
        let mut state = AttemptWindow::default();
        state.attempts.push_back((now, [0; 16]));
        state.prune(now + Duration::from_secs(179), Duration::from_secs(180));
        assert_eq!(state.attempts.len(), 1);
        state.prune(now + Duration::from_secs(180), Duration::from_secs(180));
        assert!(state.attempts.is_empty());
        state.banned_until = Some(now + Duration::from_secs(1800));
        assert!(matches!(state.check(now), Err(ApiError::RateLimited(1800))));
        state.prune(now + Duration::from_secs(1800), Duration::from_secs(180));
        assert!(state.check(now + Duration::from_secs(1800)).is_ok());
    }
}
