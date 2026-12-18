//! Versioned, authenticated client-side envelope; the server stores bytes only.
use crate::system::credentials::Secret;
use ring::{
    aead,
    rand::{SecureRandom, SystemRandom},
};
use zeroize::Zeroizing;

const MAGIC: &[u8; 8] = b"oShell\0\x01";
const SALT: usize = 16;
const NONCE: usize = 12;
const HEADER: usize = MAGIC.len() + SALT + NONCE;
const TAG_LEN: usize = 16;
pub(super) const MAX_CIPHERTEXT: usize = 4 * 1024 * 1024;

fn key(phrase: &Secret, salt: &[u8]) -> Result<aead::LessSafeKey, String> {
    let mut bytes = Zeroizing::new([0u8; 32]);
    argon2::Argon2::default()
        .hash_password_into(phrase.expose().as_bytes(), salt, bytes.as_mut())
        .map_err(|_| "无法派生快照密钥。")?;
    Ok(aead::LessSafeKey::new(
        aead::UnboundKey::new(&aead::CHACHA20_POLY1305, bytes.as_ref())
            .map_err(|_| "无法初始化快照密钥。")?,
    ))
}

pub(crate) fn encrypt(phrase: &Secret, mut plain: Zeroizing<Vec<u8>>) -> Result<Vec<u8>, String> {
    if plain.is_empty() || plain.len() > MAX_CIPHERTEXT - HEADER - TAG_LEN {
        return Err("快照大小不合法。".into());
    }
    let mut header = [0u8; HEADER];
    header[..MAGIC.len()].copy_from_slice(MAGIC);
    SystemRandom::new()
        .fill(&mut header[MAGIC.len()..])
        .map_err(|_| "无法获取系统随机数。")?;
    let nonce = aead::Nonce::try_assume_unique_for_key(&header[MAGIC.len() + SALT..])
        .map_err(|_| "无法生成快照 nonce。")?;
    let key = key(phrase, &header[MAGIC.len()..MAGIC.len() + SALT])?;
    key.seal_in_place_append_tag(nonce, aead::Aad::from(header), &mut *plain)
        .map_err(|_| "快照加密失败。")?;
    let mut output = header.to_vec();
    output.extend_from_slice(&plain);
    Ok(output)
}

pub(crate) fn decrypt(phrase: &Secret, input: &[u8]) -> Result<Zeroizing<Vec<u8>>, String> {
    if input.len() <= HEADER + TAG_LEN || input.len() > MAX_CIPHERTEXT || !input.starts_with(MAGIC)
    {
        return Err("不支持的快照版本或大小。".into());
    }
    let (header, encrypted) = input.split_at(HEADER);
    let nonce = aead::Nonce::try_assume_unique_for_key(&header[MAGIC.len() + SALT..])
        .map_err(|_| "快照 nonce 不合法。")?;
    let key = key(phrase, &header[MAGIC.len()..MAGIC.len() + SALT])?;
    let mut bytes = Zeroizing::new(encrypted.to_vec());
    let len = key
        .open_in_place(nonce, aead::Aad::from(header), bytes.as_mut())
        .map_err(|_| "无法解密快照：口令不匹配，或快照内容已损坏。")?
        .len();
    bytes.truncate(len);
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn envelope_roundtrip_rejects_bad_phrase_and_tampering() {
        let key = Secret::new("fixture-strong-passphrase".into());
        let plain = Zeroizing::new("可移植数据".as_bytes().to_vec());
        let mut wire = encrypt(&key, plain.clone()).unwrap();
        assert_ne!(wire, encrypt(&key, plain.clone()).unwrap());
        assert_eq!(decrypt(&key, &wire).unwrap().as_slice(), plain.as_slice());
        assert!(decrypt(&Secret::new("another-phrase".into()), &wire).is_err());
        wire[HEADER + 2] ^= 1;
        assert!(decrypt(&key, &wire).is_err());
        assert!(decrypt(&key, &wire[..HEADER]).is_err());
    }
}
