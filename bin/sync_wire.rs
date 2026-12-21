// Shared framing for oShell sync session. MACs authenticate, but do not encrypt, HTTP metadata.
use hmac::{Hmac, Mac};
use sha2::Sha256;

pub const SESSION: &str = "x-oshell-sync-session";
pub const SEQUENCE: &str = "x-oshell-sync-sequence";
pub const PROOF: &str = "x-oshell-sync-proof";
pub const START: &str = "v1/auth/start";
pub const FINISH: &str = "v1/auth/finish";
pub const SNAPSHOT: &str = "v1/snapshot";
pub const AUTO_SNAPSHOT: &str = "v1/auto-snapshot";
pub const MAX_JSON: usize = (4_usize * 1024 * 1024).div_ceil(3) * 4 + 256;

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
