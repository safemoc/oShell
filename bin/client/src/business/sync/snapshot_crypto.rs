//! Versioned, authenticated client-side snapshot envelope.
//!
//! The encryption key is derived from the sync phrase and a random data salt.
//! The associated data binds the envelope to one sync instance and one exact
//! server revision, so a ciphertext cannot be replayed into another slot.
use crate::system::credentials::Secret;
use ring::{
    aead,
    hkdf::{self, HKDF_SHA256},
    rand::{SecureRandom, SystemRandom},
};
use zeroize::Zeroizing;

const MAGIC: &[u8; 8] = b"oShell\0\x02";
const SALT: usize = 16;
const NONCE: usize = 12;
const HEADER: usize = MAGIC.len() + SALT + NONCE;
const TAG_LEN: usize = 16;
const MAX_PLAINTEXT: usize = MAX_CIPHERTEXT - HEADER - TAG_LEN;
pub(super) const MAX_CIPHERTEXT: usize = 64 * 1024 * 1024;
const DATA_KEY_INFO: &[u8] = b"oshell-sync-v2 snapshot key";
const BASELINE_KEY_INFO: &[u8] = b"oshell-sync-v2 baseline key";
const AAD_DOMAIN: &[u8] = b"oshell-sync-v2 aad";

fn derive_key(phrase: &Secret, salt: &[u8], info: &[u8]) -> Result<Zeroizing<[u8; 32]>, String> {
    let params =
        argon2::Params::new(65_536, 3, 1, Some(32)).map_err(|_| "无法初始化快照口令派生参数。")?;
    let argon = argon2::Argon2::new(argon2::Algorithm::Argon2id, argon2::Version::V0x13, params);
    let mut input_key = Zeroizing::new([0u8; 32]);
    argon
        .hash_password_into(phrase.expose().as_bytes(), salt, input_key.as_mut())
        .map_err(|_| "无法派生快照密钥。")?;
    let salt = hkdf::Salt::new(HKDF_SHA256, salt);
    let prk = salt.extract(input_key.as_ref());
    let info = [info];
    let okm = prk
        .expand(&info, HKDF_SHA256)
        .map_err(|_| "无法派生快照密钥。")?;
    let mut key = Zeroizing::new([0u8; 32]);
    okm.fill(key.as_mut()).map_err(|_| "无法派生快照密钥。")?;
    Ok(key)
}

fn data_key(phrase: &Secret, salt: &[u8]) -> Result<Zeroizing<[u8; 32]>, String> {
    derive_key(phrase, salt, DATA_KEY_INFO)
}

pub(crate) fn baseline_key(phrase: &Secret, salt: &[u8]) -> Result<Zeroizing<[u8; 32]>, String> {
    if salt.len() != SALT {
        return Err("同步基线密钥盐长度无效。".into());
    }
    derive_key(phrase, salt, BASELINE_KEY_INFO)
}

fn associated_data(
    header: &[u8; HEADER],
    instance_id: &str,
    base_revision: u64,
    target_revision: u64,
) -> Vec<u8> {
    let mut aad = Vec::with_capacity(AAD_DOMAIN.len() + HEADER + 4 + instance_id.len() + 16);
    aad.extend_from_slice(AAD_DOMAIN);
    aad.extend_from_slice(header);
    aad.extend_from_slice(&(instance_id.len() as u32).to_be_bytes());
    aad.extend_from_slice(instance_id.as_bytes());
    aad.extend_from_slice(&base_revision.to_be_bytes());
    aad.extend_from_slice(&target_revision.to_be_bytes());
    aad
}

fn key_for(phrase: &Secret, header: &[u8; HEADER]) -> Result<aead::LessSafeKey, String> {
    let key = data_key(phrase, &header[MAGIC.len()..MAGIC.len() + SALT])?;
    Ok(aead::LessSafeKey::new(
        aead::UnboundKey::new(&aead::CHACHA20_POLY1305, key.as_ref())
            .map_err(|_| "无法初始化快照密钥。")?,
    ))
}

pub(crate) fn encrypt(
    phrase: &Secret,
    instance_id: &str,
    base_revision: u64,
    plain: Zeroizing<Vec<u8>>,
) -> Result<Vec<u8>, String> {
    if plain.is_empty() || plain.len() > MAX_PLAINTEXT || instance_id.len() > 128 {
        return Err("快照大小不合法。".into());
    }
    let target_revision = base_revision
        .checked_add(1)
        .ok_or("服务器版本已不能继续递增。")?;
    let mut header = [0u8; HEADER];
    header[..MAGIC.len()].copy_from_slice(MAGIC);
    SystemRandom::new()
        .fill(&mut header[MAGIC.len()..])
        .map_err(|_| "无法获取系统随机数。")?;
    let nonce = aead::Nonce::try_assume_unique_for_key(&header[MAGIC.len() + SALT..])
        .map_err(|_| "无法生成快照 nonce。")?;
    let key = key_for(phrase, &header)?;
    let aad = associated_data(&header, instance_id, base_revision, target_revision);
    let mut bytes = plain;
    key.seal_in_place_append_tag(nonce, aead::Aad::from(aad), &mut *bytes)
        .map_err(|_| "快照加密失败。")?;
    let mut output = header.to_vec();
    output.extend_from_slice(&bytes);
    Ok(output)
}

pub(crate) fn decrypt(
    phrase: &Secret,
    input: &[u8],
    instance_id: &str,
    revision: u64,
) -> Result<Zeroizing<Vec<u8>>, String> {
    if input.len() <= HEADER + TAG_LEN
        || input.len() > MAX_CIPHERTEXT
        || !input.starts_with(MAGIC)
        || instance_id.len() > 128
        || revision == 0
    {
        return Err("不支持的快照版本或大小。".into());
    }
    let (header, encrypted) = input.split_at(HEADER);
    let header: &[u8; HEADER] = header.try_into().map_err(|_| "不支持的空保护快照头。")?;
    let nonce = aead::Nonce::try_assume_unique_for_key(&header[MAGIC.len() + SALT..])
        .map_err(|_| "快照 nonce 不合法。")?;
    let key = key_for(phrase, header)?;
    let base_revision = revision - 1;
    let aad = associated_data(header, instance_id, base_revision, revision);
    let mut bytes = Zeroizing::new(encrypted.to_vec());
    let len = key
        .open_in_place(nonce, aead::Aad::from(aad), bytes.as_mut())
        .map_err(|_| "无法解密快照：口令不匹配，或快照内容已损坏。")?
        .len();
    bytes.truncate(len);
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn phrase(value: &str) -> Secret {
        Secret::new(value.into())
    }

    #[test]
    fn envelope_roundtrip_binds_instance_and_revision() {
        let key = phrase("fixture-passphrase");
        let plain = Zeroizing::new("可移植数据".as_bytes().to_vec());
        let wire = encrypt(&key, "instance-a", 4, plain.clone()).unwrap();
        assert_ne!(wire, encrypt(&key, "instance-a", 4, plain.clone()).unwrap());
        assert_eq!(
            decrypt(&key, &wire, "instance-a", 5).unwrap().as_slice(),
            plain.as_slice()
        );
        assert!(decrypt(&key, &wire, "instance-b", 5).is_err());
        assert!(decrypt(&key, &wire, "instance-a", 6).is_err());
        assert!(decrypt(&key, &wire, "instance-a", 4).is_err());
        assert!(decrypt(&phrase("wrong-passphrase"), &wire, "instance-a", 5).is_err());
        let mut changed = wire.clone();
        changed[HEADER + 2] ^= 1;
        assert!(decrypt(&key, &changed, "instance-a", 5).is_err());
        assert!(decrypt(&key, &wire[..HEADER], "instance-a", 5).is_err());
    }
}
