use std::{
    collections::{HashMap, VecDeque},
    io::{self, IsTerminal},
    net::IpAddr,
    path::Path,
    time::{Duration, Instant},
};

use argon2::{Algorithm, Argon2, Params, Version};
use hmac::Mac;
use rand::{RngCore, rngs::OsRng};
use zeroize::Zeroizing;

use super::{ApiError, B64, Challenge, Engine as _, Finish, Start, Startup, Verified, wire};

const MAX_IPS: usize = 4096;
const MAX_CHALLENGES: usize = 4096;
const MAX_SESSIONS: usize = 4096;

#[derive(Clone, Copy)]
pub(super) struct Policy {
    pub window: Duration,
    pub attempts: usize,
    pub ban: Duration,
    pub proof_ttl: Duration,
    pub session_ttl: Duration,
}

#[derive(Default)]
struct AttemptWindow {
    // A reserved slot counts until a matching proof succeeds.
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
    client_nonce: [u8; wire::NONCE_LEN],
    server_nonce: [u8; wire::NONCE_LEN],
}

struct Session {
    ip: IpAddr,
    expiration: Instant,
    key: Zeroizing<[u8; 32]>,
    last_sequence: u64,
}

pub(super) struct RequestProof {
    pub id: [u8; 16],
    pub sequence: u64,
    pub operation: u8,
    pub proof: [u8; 32],
}

pub(super) struct Auth {
    policy: Policy,
    auth_salt: [u8; wire::AUTH_SALT_LEN],
    verifier: Zeroizing<[u8; wire::VERIFIER_LEN]>,
    instance: [u8; wire::INSTANCE_ID_LEN],
    sessions: HashMap<[u8; 16], Session>,
    last_cleanup: Instant,
    ips: HashMap<IpAddr, AttemptWindow>,
    pending: HashMap<[u8; 16], Pending>,
    max_ciphertext: usize,
}

impl Auth {
    pub(super) fn new(
        policy: Policy,
        auth_salt: &str,
        verifier: &str,
        instance: &str,
        kdf: &str,
        max_ciphertext: usize,
    ) -> Startup<Self> {
        let expected = format!(
            "argon2id,m={},t={},p={}",
            wire::KDF_M_COST,
            wire::KDF_T_COST,
            wire::KDF_P_COST
        );
        if kdf != expected {
            return Err("Unsupported OSHELL_SYNC_KDF; re-run provisioning");
        }
        let salt =
            decode_fixed::<{ wire::AUTH_SALT_LEN }>(auth_salt, "Invalid OSHELL_SYNC_AUTH_SALT")?;
        let verifier =
            decode_fixed::<{ wire::VERIFIER_LEN }>(verifier, "Invalid OSHELL_SYNC_VERIFIER")?;
        let instance = decode_fixed::<{ wire::INSTANCE_ID_LEN }>(
            instance,
            "Invalid OSHELL_SYNC_SYNC_INSTANCE_ID",
        )?;
        let now = Instant::now();
        Ok(Self {
            policy,
            auth_salt: salt,
            verifier: Zeroizing::new(verifier),
            instance,
            sessions: HashMap::new(),
            last_cleanup: now,
            ips: HashMap::new(),
            pending: HashMap::new(),
            max_ciphertext,
        })
    }

    fn cleanup(&mut self, now: Instant) {
        if now.duration_since(self.last_cleanup) >= Duration::from_secs(1) {
            self.pending.retain(|_, pending| pending.expiration > now);
            self.sessions.retain(|_, session| session.expiration > now);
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

    fn clear_attempt(&mut self, ip: IpAddr, id: &[u8; 16]) {
        if let Some(window) = self.ips.get_mut(&ip) {
            window.attempts.retain(|(_, reserved)| reserved != id);
            if window.attempts.is_empty() && window.banned_until.is_none() {
                self.ips.remove(&ip);
            }
        }
    }

    fn id() -> Result<[u8; 16], ApiError> {
        let mut id = [0; 16];
        OsRng.try_fill_bytes(&mut id).map_err(|_| ApiError::Busy)?;
        Ok(id)
    }

    fn nonce() -> Result<[u8; wire::NONCE_LEN], ApiError> {
        let mut nonce = [0; wire::NONCE_LEN];
        OsRng
            .try_fill_bytes(&mut nonce)
            .map_err(|_| ApiError::Busy)?;
        Ok(nonce)
    }

    pub(super) fn start(&mut self, ip: IpAddr, body: Option<Start>) -> Result<Challenge, ApiError> {
        let now = Instant::now();
        let id = loop {
            let id = Self::id()?;
            if !self.pending.contains_key(&id) && !self.sessions.contains_key(&id) {
                break id;
            }
        };
        self.reserve(ip, id, now)?;
        if self.pending.len() >= MAX_CHALLENGES {
            return Err(ApiError::Busy);
        }
        let client_nonce = body
            .and_then(|body| B64.decode(body.client_nonce).ok())
            .and_then(|bytes| bytes.try_into().ok())
            .ok_or(ApiError::BadRequest)?;
        let server_nonce = Self::nonce()?;
        self.pending.insert(
            id,
            Pending {
                ip,
                expiration: now + self.policy.proof_ttl,
                client_nonce,
                server_nonce,
            },
        );
        Ok(Challenge {
            protocol_version: wire::PROTOCOL_VERSION,
            sync_instance_id: B64.encode(self.instance),
            auth_salt: B64.encode(self.auth_salt),
            kdf_m_cost: wire::KDF_M_COST,
            kdf_t_cost: wire::KDF_T_COST,
            kdf_p_cost: wire::KDF_P_COST,
            max_ciphertext: self.max_ciphertext,
            challenge_id: B64.encode(id),
            server_nonce: B64.encode(server_nonce),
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
            let id = <[u8; 16]>::try_from(B64.decode(body.challenge_id).ok()?).ok()?;
            let proof = <[u8; 32]>::try_from(B64.decode(body.proof).ok()?).ok()?;
            Some((id, proof))
        });
        let Some((id, proof)) = parsed else {
            self.reserve(ip, Self::id()?, now)?;
            return Err(ApiError::AuthFailed);
        };
        let Some(pending) = self.pending.get(&id) else {
            // An unknown challenge counts as a failed attempt.
            self.reserve(ip, Self::id()?, now)?;
            return Err(ApiError::AuthFailed);
        };
        if pending.ip != ip {
            // Do not consume another origin's challenge on a failed binding attempt.
            self.reserve(ip, Self::id()?, now)?;
            return Err(ApiError::AuthFailed);
        }
        if pending.expiration <= now {
            self.pending.remove(&id);
            self.reserve(ip, Self::id()?, now)?;
            return Err(ApiError::AuthFailed);
        }
        let pending = self.pending.remove(&id).expect("checked above");
        let expected = wire::auth_proof(
            self.verifier.as_ref(),
            &self.instance,
            &id,
            &pending.client_nonce,
            &pending.server_nonce,
        );
        if expected.verify_slice(&proof).is_err() {
            return Err(ApiError::AuthFailed);
        }
        if self.sessions.len() >= MAX_SESSIONS {
            return Err(ApiError::Busy);
        }
        let mut session_id = Self::id()?;
        while self.sessions.contains_key(&session_id) {
            session_id = Self::id()?;
        }
        let secret = wire::session_secret(
            self.verifier.as_ref(),
            &self.instance,
            &id,
            &pending.client_nonce,
            &pending.server_nonce,
            &session_id,
        );
        let key = Zeroizing::new(secret);
        let confirmation = wire::mac(key.as_ref(), &session_id, 0, wire::CONFIRM, 200, b"")
            .finalize()
            .into_bytes();
        self.sessions.insert(
            session_id,
            Session {
                ip,
                expiration: now + self.policy.session_ttl,
                key,
                last_sequence: 0,
            },
        );
        self.clear_attempt(ip, &id);
        Ok(Verified {
            session_id: B64.encode(session_id),
            proof: B64.encode(confirmation),
        })
    }

    pub(super) fn verify(
        &mut self,
        ip: IpAddr,
        auth: &RequestProof,
        body: &[u8],
    ) -> Result<Zeroizing<[u8; 32]>, ApiError> {
        let now = Instant::now();
        self.cleanup(now);
        if let Some(attempts) = self.ips.get(&ip) {
            attempts.check(now)?;
        }
        let session = self
            .sessions
            .get_mut(&auth.id)
            .ok_or(ApiError::AuthFailed)?;
        if session.ip != ip || session.expiration <= now || auth.sequence <= session.last_sequence {
            return Err(ApiError::AuthFailed);
        }
        wire::mac(
            session.key.as_ref(),
            &auth.id,
            auth.sequence,
            auth.operation,
            0,
            body,
        )
        .verify_slice(&auth.proof)
        .map_err(|_| ApiError::AuthFailed)?;
        session.last_sequence = auth.sequence;
        Ok(session.key.clone())
    }
}

fn decode_fixed<const N: usize>(value: &str, error: &'static str) -> Startup<[u8; N]> {
    let bytes = B64.decode(value).map_err(|_| error)?;
    bytes.try_into().map_err(|_| error)
}

fn validate_phrase(phrase: &str) -> Startup<()> {
    if phrase.is_empty() {
        return Err("The sync phrase must not be empty");
    }
    if phrase.len() > 512 {
        return Err("The sync phrase must be at most 512 UTF-8 bytes");
    }
    if phrase.chars().any(char::is_control) {
        return Err("The sync phrase must not contain control characters");
    }
    Ok(())
}

fn derive_verifier(phrase: &str, salt: &[u8; wire::AUTH_SALT_LEN]) -> Startup<Zeroizing<[u8; 32]>> {
    let params = Params::new(
        wire::KDF_M_COST,
        wire::KDF_T_COST,
        wire::KDF_P_COST,
        Some(32),
    )
    .map_err(|_| "Invalid password-hashing parameters")?;
    let argon = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
    let mut verifier = Zeroizing::new([0u8; 32]);
    argon
        .hash_password_into(phrase.as_bytes(), salt, verifier.as_mut())
        .map_err(|_| "Password hashing failed")?;
    Ok(verifier)
}

pub fn provision(path: &Path) -> Startup<()> {
    provision_with_settings(path, "")
}

pub(super) fn provision_with_settings(path: &Path, settings: &str) -> Startup<()> {
    if !io::stdin().is_terminal() || !io::stderr().is_terminal() {
        return Err("Run provisioning in an interactive terminal");
    }
    match std::fs::symlink_metadata(path) {
        Ok(_) => return Err("Sync configuration already exists; will not overwrite"),
        Err(e) if e.kind() == io::ErrorKind::NotFound => (),
        Err(_) => return Err("Could not access sync ENV configuration"),
    }
    let passphrase = Zeroizing::new(
        rpassword::prompt_password("Sync passphrase: ")
            .map_err(|_| "Could not read the passphrase")?,
    );
    validate_phrase(passphrase.as_str())?;
    let repeated = Zeroizing::new(
        rpassword::prompt_password("Repeat sync passphrase: ")
            .map_err(|_| "Could not read the passphrase confirmation")?,
    );
    if *passphrase != *repeated {
        return Err("Passphrases do not match");
    }
    let mut auth_salt = [0u8; wire::AUTH_SALT_LEN];
    let mut instance = [0u8; wire::INSTANCE_ID_LEN];
    let mut rng = OsRng;
    rng.try_fill_bytes(&mut auth_salt)
        .map_err(|_| "Could not generate random values")?;
    rng.try_fill_bytes(&mut instance)
        .map_err(|_| "Could not generate random values")?;
    let verifier = derive_verifier(passphrase.as_str(), &auth_salt)?;
    let content = Zeroizing::new(format!(
        "OSHELL_SYNC_PROTOCOL_VERSION={}\nOSHELL_SYNC_KDF=argon2id,m={},t={},p={}\nOSHELL_SYNC_AUTH_SALT={}\nOSHELL_SYNC_VERIFIER={}\nOSHELL_SYNC_SYNC_INSTANCE_ID={}\n{settings}",
        wire::PROTOCOL_VERSION,
        wire::KDF_M_COST,
        wire::KDF_T_COST,
        wire::KDF_P_COST,
        B64.encode(auth_salt),
        B64.encode(verifier.as_ref()),
        B64.encode(instance)
    ));
    super::setup::write_new(path, content.as_bytes())?;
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

    #[test]
    fn phrase_validation_has_no_minimum_or_trimming() {
        assert!(validate_phrase("a").is_ok());
        assert!(validate_phrase("  ").is_ok());
        assert!(validate_phrase("").is_err());
        assert!(validate_phrase("a\tb").is_err());
        assert!(validate_phrase("a\nb").is_err());
        assert!(validate_phrase(&"a".repeat(512)).is_ok());
        assert!(validate_phrase(&"a".repeat(513)).is_err());
    }
}
