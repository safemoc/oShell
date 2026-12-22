use std::{
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

use ring::{
    aead,
    rand::{SecureRandom, SystemRandom},
};
use tempfile::{Builder, TempPath};
use uuid::Uuid;
use zeroize::Zeroizing;

use super::{Secret, Source};

const PREFIX: &str = "oshell-managed:";
pub(crate) const DRAFT_IDENTITY: &str = "oshell-draft-identity";
const MAX_KEY: usize = 64 * 1024;
const NONCE_LEN: usize = 12;
const TAG_LEN: usize = 16;

#[derive(Clone)]
pub(crate) struct PrivateKey(Zeroizing<String>);

impl std::fmt::Debug for PrivateKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PrivateKey(..)")
    }
}

impl serde::Serialize for PrivateKey {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.expose())
    }
}

impl<'de> serde::Deserialize<'de> for PrivateKey {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = <String as serde::Deserialize>::deserialize(deserializer)?;
        Self::parse(value).map_err(serde::de::Error::custom)
    }
}

impl PrivateKey {
    pub(crate) fn parse(text: String) -> Result<Self, &'static str> {
        let mut text = Zeroizing::new(text);
        if text.len() > MAX_KEY
            || text
                .chars()
                .any(|c| !c.is_ascii() || c.is_ascii_control() && !matches!(c, '\r' | '\n' | '\t'))
        {
            return Err("私钥内容无效或超过 64 KiB。");
        }
        let trimmed = text.trim();
        let Some((first, rest)) = trimmed.split_once('\n') else {
            return Err("请选择私钥文件，或复制包含完整首尾标记的私钥文本。");
        };
        let first = first.trim_end_matches('\r');
        let Some(kind) = first
            .strip_prefix("-----BEGIN ")
            .and_then(|s| s.strip_suffix("-----"))
            .filter(|s| {
                matches!(
                    *s,
                    "OPENSSH PRIVATE KEY"
                        | "RSA PRIVATE KEY"
                        | "EC PRIVATE KEY"
                        | "DSA PRIVATE KEY"
                        | "PRIVATE KEY"
                        | "ENCRYPTED PRIVATE KEY"
                )
            })
        else {
            return Err("请选择 SSH 私钥，不是公钥或路径。");
        };
        let footer = format!("-----END {kind}-----");
        if rest.lines().last() != Some(&footer)
            || rest.lines().count() < 2
            || rest.matches("-----END ").count() != 1
            || rest.contains("-----BEGIN ")
        {
            return Err("私钥文本不完整。");
        }
        // Clipboard/Windows files can use CRLF or include blank outer lines.
        // Normalize the delimited key without exposing it in dialog state or logs.
        text = Zeroizing::new(trimmed.replace("\r\n", "\n"));
        // OpenSSH expects the terminating newline.
        if text.len() == MAX_KEY {
            return Err("私钥超过 64 KiB。");
        }
        text.push('\n');
        Ok(Self(text))
    }

    pub(crate) fn from_file(path: &Path) -> Result<Self, &'static str> {
        if !fs::metadata(path).is_ok_and(|meta| meta.is_file()) {
            return Err("所选项目不是可读的普通私钥文件。");
        }
        let mut bytes = Zeroizing::new(Vec::new());
        let file = File::open(path).map_err(|_| "无法读取所选私钥文件。")?;
        if !file.metadata().is_ok_and(|meta| meta.is_file()) {
            return Err("所选项目不是普通私钥文件。");
        }
        file.take((MAX_KEY + 1) as u64)
            .read_to_end(&mut bytes)
            .map_err(|_| "无法读取所选私钥文件。")?;
        let text = std::str::from_utf8(&bytes).map_err(|_| "所选私钥不是文本格式。")?;
        Self::parse(text.to_owned())
    }

    pub(crate) fn expose(&self) -> &str {
        &self.0
    }

    pub(crate) fn for_ssh(&self) -> io::Result<TempPath> {
        let mut file = Builder::new()
            .prefix("oshell-key-")
            .tempfile_in(crate::system::temporary_directory())?;
        #[cfg(windows)]
        protect_windows(file.path())?;
        file.write_all(self.expose().as_bytes())?;
        file.flush()?;
        Ok(file.into_temp_path())
    }
}

#[cfg(windows)]
fn protect_windows(path: &Path) -> io::Result<()> {
    use std::{os::windows::process::CommandExt, process::Command};
    // Restrict the empty file before any key material is written.
    let output = Command::new("whoami.exe")
        .creation_flags(0x08000000)
        .args(["/user", "/fo", "csv", "/nh"])
        .output()?;
    let sid = output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout))
        .and_then(|s| {
            s.trim()
                .rsplit(',')
                .next()
                .map(|part| part.trim_matches('"').to_owned())
        })
        .filter(|sid| {
            sid.starts_with("S-") && sid[2..].bytes().all(|b| b.is_ascii_digit() || b == b'-')
        })
        .ok_or_else(|| io::Error::other("无法确定私钥文件的本机账户。"))?;
    let status = Command::new("icacls.exe")
        .creation_flags(0x08000000)
        .arg(path)
        .args(["/inheritance:r", "/grant:r", &format!("*{sid}:F")])
        .output()?;
    if !status.status.success() {
        return Err(io::Error::other("无法限制临时私钥的文件权限。"));
    }
    Ok(())
}

/// A stored path beginning with the reserved prefix is an opaque reference, not a filesystem path.
pub(crate) fn id(marker: &str) -> Option<Uuid> {
    let value = marker.strip_prefix(PREFIX)?;
    let id = Uuid::parse_str(value).ok()?;
    (id.hyphenated().to_string() == value).then_some(id)
}

pub(crate) fn managed(marker: &str) -> bool {
    marker.starts_with(PREFIX)
}

fn vault_path(id: Uuid) -> io::Result<PathBuf> {
    Ok(crate::system::storage::data_dir()?
        .join("identities")
        .join(format!("{id}.sealed")))
}

fn wrap_id(id: Uuid) -> String {
    id.to_string()
}

fn cipher(bytes: &[u8]) -> io::Result<aead::LessSafeKey> {
    Ok(aead::LessSafeKey::new(
        aead::UnboundKey::new(&aead::CHACHA20_POLY1305, bytes)
            .map_err(|_| io::Error::other("无效的私钥保护密钥。"))?,
    ))
}

fn seal(id: Uuid, key: &PrivateKey, wrapping: &[u8]) -> io::Result<Vec<u8>> {
    let mut nonce = [0u8; NONCE_LEN];
    SystemRandom::new()
        .fill(&mut nonce)
        .map_err(|_| io::Error::other("无法生成随机数。"))?;
    let mut body = Zeroizing::new(key.expose().as_bytes().to_vec());
    cipher(wrapping)?
        .seal_in_place_append_tag(
            aead::Nonce::assume_unique_for_key(nonce),
            aead::Aad::from(id.as_bytes()),
            &mut *body,
        )
        .map_err(|_| io::Error::other("无法加密私钥。"))?;
    let mut sealed = nonce.to_vec();
    sealed.extend_from_slice(&body);
    Ok(sealed)
}

fn unseal(id: Uuid, sealed: Vec<u8>, wrapping: &[u8]) -> io::Result<PrivateKey> {
    let mut sealed = Zeroizing::new(sealed);
    if !(NONCE_LEN + TAG_LEN + 1..=MAX_KEY + NONCE_LEN + TAG_LEN).contains(&sealed.len()) {
        return Err(io::Error::other("托管私钥文件格式无效。"));
    }
    let nonce = aead::Nonce::try_assume_unique_for_key(&sealed[..NONCE_LEN])
        .map_err(|_| io::Error::other("托管私钥文件格式无效。"))?;
    let plain = cipher(wrapping)?
        .open_in_place(
            nonce,
            aead::Aad::from(id.as_bytes()),
            &mut sealed[NONCE_LEN..],
        )
        .map_err(|_| io::Error::other("无法解密托管私钥。"))?;
    let text = std::str::from_utf8(plain).map_err(|_| io::Error::other("托管私钥内容无效。"))?;
    PrivateKey::parse(text.to_owned()).map_err(io::Error::other)
}

pub(crate) struct PendingIdentity {
    id: Uuid,
    path: PathBuf,
    retained: bool,
}

impl PendingIdentity {
    pub(crate) fn marker(&self) -> String {
        format!("{PREFIX}{}", self.id)
    }
    pub(crate) fn retain(mut self) {
        self.retained = true;
    }
}

impl Drop for PendingIdentity {
    fn drop(&mut self) {
        if !self.retained {
            let _ = fs::remove_file(&self.path);
            let _ = super::remove(&wrap_id(self.id));
        }
    }
}

pub(crate) fn save(key: &PrivateKey) -> io::Result<PendingIdentity> {
    let id = Uuid::new_v4();
    let path = vault_path(id)?;
    let directory = path
        .parent()
        .ok_or_else(|| io::Error::other("无法定位私钥目录。"))?;
    fs::create_dir_all(directory)?;
    let mut wrapping = Zeroizing::new([0u8; 32]);
    SystemRandom::new()
        .fill(&mut *wrapping)
        .map_err(|_| io::Error::other("无法生成私钥保护密钥。"))?;
    let sealed = seal(id, key, &*wrapping)?;
    let mut temp = Builder::new().prefix(".identity-").tempfile_in(directory)?;
    temp.write_all(&sealed)?;
    temp.as_file_mut().sync_all()?;
    let _ = temp
        .persist_noclobber(&path)
        .map_err(|_| io::Error::other("无法保存加密私钥。"))?;
    let pending = PendingIdentity {
        id,
        path,
        retained: false,
    };
    use base64::{Engine, engine::general_purpose::STANDARD};
    super::save(&wrap_id(id), &Secret::new(STANDARD.encode(&*wrapping)))
        .map_err(|_| io::Error::other("无法保存私钥保护密钥，请检查系统凭据服务。"))?;
    Ok(pending)
}

pub(crate) fn load(marker: &str) -> io::Result<PrivateKey> {
    let id = id(marker).ok_or_else(|| io::Error::other("无效的托管私钥引用。"))?;
    let wrapping = Source::Saved(wrap_id(id))
        .resolve()
        .map_err(|_| io::Error::other("无法读取托管私钥的系统保护密钥。"))?
        .ok_or_else(|| io::Error::other("未找到托管私钥的系统保护密钥。"))?;
    use base64::{Engine, engine::general_purpose::STANDARD};
    let bytes = Zeroizing::new(
        STANDARD
            .decode(wrapping.expose())
            .map_err(|_| io::Error::other("无效的私钥保护密钥。"))?,
    );
    let mut sealed = Vec::new();
    File::open(vault_path(id)?)?
        .take((MAX_KEY + NONCE_LEN + TAG_LEN + 1) as u64)
        .read_to_end(&mut sealed)?;
    unseal(id, sealed, &bytes)
}

/// Remove a managed private key and its wrapping key from this machine.
pub(crate) fn remove(marker: &str) -> io::Result<()> {
    let id = id(marker).ok_or_else(|| io::Error::other("无效的托管私钥引用。"))?;
    match fs::remove_file(vault_path(id)?) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
        _ => {}
    }
    match super::remove(&wrap_id(id)) {
        Err(error) => Err(io::Error::other(error)),
        Ok(()) => Ok(()),
    }
}

pub(crate) fn materialize(path: &str, draft: Option<&PrivateKey>) -> io::Result<Option<TempPath>> {
    if let Some(key) = draft {
        return key.for_ssh().map(Some);
    }
    if path == DRAFT_IDENTITY {
        return Err(io::Error::other("未找到此次连接选定的私钥。"));
    }
    if managed(path) {
        return load(path)?.for_ssh().map(Some);
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(crate) const FIXTURE: &str =
        "-----BEGIN OPENSSH PRIVATE KEY-----\nZml4dHVyZQ==\n-----END OPENSSH PRIVATE KEY-----\n";

    #[test]
    fn managed_ciphertext_rejects_mismatched_id_key_and_tampering() {
        let key = PrivateKey::parse(FIXTURE.into()).unwrap();
        let id = Uuid::new_v4();
        let wrapping = [23u8; 32];
        let sealed = seal(id, &key, &wrapping).unwrap();
        assert!(
            !sealed
                .windows(FIXTURE.len())
                .any(|window| window == FIXTURE.as_bytes())
        );
        assert_eq!(
            unseal(id, sealed.clone(), &wrapping).unwrap().expose(),
            FIXTURE
        );
        assert!(unseal(Uuid::new_v4(), sealed.clone(), &wrapping).is_err());
        assert!(unseal(id, sealed.clone(), &[24u8; 32]).is_err());
        let mut tampered = sealed;
        *tampered.last_mut().unwrap() ^= 1;
        assert!(unseal(id, tampered, &wrapping).is_err());
    }

    #[test]
    fn paste_is_limited_and_rejects_paths_public_keys_and_partial_blocks() {
        assert!(PrivateKey::parse("~/.ssh/id_rsa".into()).is_err());
        assert!(PrivateKey::parse("ssh-ed25519 AAAA".into()).is_err());
        assert!(PrivateKey::parse("-----BEGIN OPENSSH PRIVATE KEY-----\nAAAA".into()).is_err());
        assert!(PrivateKey::parse("x".repeat(MAX_KEY + 1)).is_err());
        assert_eq!(
            PrivateKey::parse(FIXTURE.trim_end().into())
                .unwrap()
                .expose(),
            FIXTURE
        );
    }
}

pub(crate) fn choose() -> Result<Option<PrivateKey>, &'static str> {
    #[cfg(target_os = "linux")]
    let mut command = {
        let mut cmd = std::process::Command::new("zenity");
        cmd.args([
            "--file-selection",
            &format!("--title={}", crate::i18n::localize("选择 SSH 私钥")),
            &format!("--file-filter={}", crate::i18n::localize("所有文件 | *")),
        ]);
        cmd
    };
    #[cfg(target_os = "macos")]
    let mut command = {
        let mut cmd = std::process::Command::new("/usr/bin/osascript");
        cmd.args([
            "-e",
            "try",
            "-e",
            "return POSIX path of (choose file with prompt \"Choose SSH private key\")",
            "-e",
            "on error number -128",
            "-e",
            "return \"\"",
            "-e",
            "end try",
        ]);
        cmd
    };
    #[cfg(target_os = "windows")]
    let mut command = {
        use std::os::windows::process::CommandExt;
        let mut cmd = std::process::Command::new("powershell.exe");
        cmd.creation_flags(0x08000000).args(["-NoProfile", "-STA", "-Command",
            "[Console]::OutputEncoding=[Text.UTF8Encoding]::new(); Add-Type -AssemblyName System.Windows.Forms; $d=[System.Windows.Forms.OpenFileDialog]::new(); $d.Title='Choose SSH private key'; $d.Filter='All files|*.*'; if($d.ShowDialog() -eq 'OK'){ [Console]::WriteLine($d.FileName) }"]);
        cmd
    };

    let output = command.output().map_err(|_| "无法打开私钥文件选择器。")?;
    if cfg!(target_os = "linux") && output.status.code() == Some(1) && output.stderr.is_empty() {
        return Ok(None);
    }
    if !output.status.success() {
        return Err("无法打开私钥文件选择器。".into());
    }
    let path = String::from_utf8(output.stdout).map_err(|_| "无法读取所选私钥的文件名。")?;
    let path = path.trim_end_matches(['\r', '\n']);
    (!path.is_empty())
        .then(|| PrivateKey::from_file(Path::new(path)))
        .transpose()
}
