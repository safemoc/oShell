// Shared framing for oShell sync session. MACs authenticate, but do not encrypt, HTTP metadata.
use hmac::{Hmac, Mac};
use sha2::Sha256;

pub const PROTOCOL_VERSION: u32 = 2;
pub const KDF_M_COST: u32 = 65_536;
pub const KDF_T_COST: u32 = 3;
pub const KDF_P_COST: u32 = 1;
pub const AUTH_SALT_LEN: usize = 16;
#[allow(dead_code)]
pub const VERIFIER_LEN: usize = 32;
pub const INSTANCE_ID_LEN: usize = 16;
pub const NONCE_LEN: usize = 32;
pub const CHALLENGE_LEN: usize = 16;
pub const SESSION_VALUES_LEN: usize = 16;

pub const SESSION: &str = "x-oshell-sync-session";
pub const SEQUENCE: &str = "x-oshell-sync-sequence";
pub const PROOF: &str = "x-oshell-sync-proof";
pub const START: &str = "v1/auth/start";
pub const FINISH: &str = "v1/auth/finish";
pub const SNAPSHOT: &str = "v1/snapshot";
pub const MAX_CIPHERTEXT: usize = 64 * 1024 * 1024;
#[allow(dead_code)]
pub const MIN_CIPHERTEXT: usize = 1024;
pub const fn max_json(max_ciphertext: usize) -> usize {
    max_ciphertext.div_ceil(3) * 4 + 512
}

pub fn mac(
    key: &[u8],
    id: &[u8; 16],
    sequence: u64,
    operation: u8,
    status: u16,
    body: &[u8],
) -> Hmac<Sha256> {
    let mut mac = Hmac::<Sha256>::new_from_slice(key).expect("HMAC accepts any key length");
    mac.update(b"oShell/sync/session-auth\0");
    mac.update(id);
    mac.update(&sequence.to_be_bytes());
    mac.update(&[operation]);
    mac.update(&status.to_be_bytes());
    mac.update(body);
    mac
}

pub const CONFIRM: u8 = 0;
pub const READ: u8 = 1;
pub const WRITE: u8 = 2;

pub fn auth_proof(
    verifier: &[u8],
    instance: &[u8; INSTANCE_ID_LEN],
    challenge: &[u8; CHALLENGE_LEN],
    client_nonce: &[u8; NONCE_LEN],
    server_nonce: &[u8; NONCE_LEN],
) -> Hmac<Sha256> {
    let mut mac = Hmac::<Sha256>::new_from_slice(verifier).expect("HMAC accepts any key length");
    mac.update(b"oShell/sync/auth\0");
    mac.update(&PROTOCOL_VERSION.to_be_bytes());
    mac.update(instance);
    mac.update(challenge);
    mac.update(client_nonce);
    mac.update(server_nonce);
    mac.update(b"oshell-yes");
    mac
}

pub fn session_secret(
    verifier: &[u8],
    instance: &[u8; INSTANCE_ID_LEN],
    challenge: &[u8; CHALLENGE_LEN],
    client_nonce: &[u8; NONCE_LEN],
    server_nonce: &[u8; NONCE_LEN],
    session: &[u8; SESSION_VALUES_LEN],
) -> [u8; 32] {
    let mut salt = [0u8; NONCE_LEN * 2];
    salt[..NONCE_LEN].copy_from_slice(client_nonce);
    salt[NONCE_LEN..].copy_from_slice(server_nonce);
    let prk = hmac_sha256(&salt, verifier);
    let mut info = Vec::with_capacity(64);
    info.extend_from_slice(b"oShell/sync/session\0");
    info.extend_from_slice(&PROTOCOL_VERSION.to_be_bytes());
    info.extend_from_slice(instance);
    info.extend_from_slice(challenge);
    info.extend_from_slice(session);
    let mut expand = Hmac::<Sha256>::new_from_slice(&prk).expect("HMAC accepts any key length");
    expand.update(&info);
    expand.update(&[1]);
    let mut out = [0u8; 32];
    out.copy_from_slice(&expand.finalize().into_bytes());
    out
}

fn hmac_sha256(key: &[u8], data: &[u8]) -> [u8; 32] {
    let mut mac = Hmac::<Sha256>::new_from_slice(key).expect("HMAC accepts any key length");
    mac.update(data);
    mac.finalize().into_bytes().into()
}
