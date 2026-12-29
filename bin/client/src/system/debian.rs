use std::{
    collections::HashMap,
    env,
    ffi::OsString,
    fs::{self, DirBuilder, File},
    io::{self, Write},
    os::unix::{
        ffi::{OsStrExt, OsStringExt},
        fs::DirBuilderExt,
    },
    path::{Path, PathBuf},
    process::Command,
    sync::OnceLock,
};

use secret_service::{EncryptionType, blocking::SecretService};
use sha2::{Digest, Sha256};

const BINARY: &str = "/usr/bin/oShell";
const REGISTRY: &str = "uninstall-paths";
const UNINSTALL_MARKER: &str = "/run/o-shell-uninstalling";
pub(super) static TEMP_DIRECTORY: OnceLock<PathBuf> = OnceLock::new();

pub(crate) fn start() -> io::Result<Option<File>> {
    let action = match env::args_os()
        .nth(1)
        .as_deref()
        .and_then(|arg| arg.to_str())
    {
        Some("--check-uninstall-data") => Some(false),
        Some("--remove-uninstall-data") => Some(true),
        _ => None,
    };
    if let Some(remove) = action.filter(|_| !cfg!(debug_assertions)) {
        clean_account(remove)?;
        std::process::exit(0);
    }

    if cfg!(debug_assertions) || env::current_exe()? != Path::new(BINARY) {
        return Ok(None);
    }
    // The package's prerm takes the exclusive lock on this same inode.
    let binary = File::open("/proc/self/exe")?;
    binary
        .try_lock_shared()
        .map_err(|_| io::Error::other("无法启动：oShell 正在卸载。"))?;
    if Path::new(UNINSTALL_MARKER).try_exists()? {
        return Err(io::Error::other("无法启动：oShell 正在卸载。"));
    }
    let [default_data, _] = default_directories(&account_home()?);
    validate_directory(&default_data)?;
    let registry = default_data.join(REGISTRY);
    let data = super::storage::data_dir()?;
    let config = crate::config::config_path()
        .and_then(|path| path.parent().map(Path::to_owned))
        .ok_or_else(|| io::Error::other("找不到应用配置目录"))?;
    register(&registry, &data)?;
    register(&registry, &config)?;
    let uid = rustix::process::geteuid().as_raw();
    let runtime = PathBuf::from(format!("/run/user/{uid}"));
    let temporary = if runtime.is_dir() {
        let directory = runtime.join("oShell");
        register(&registry, &directory)?;
        directory
    } else {
        data.join("tmp")
    };
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&temporary)?;
    validate_directory(&temporary)?;
    let _ = TEMP_DIRECTORY.set(temporary);
    Ok(Some(binary))
}

fn account_home() -> io::Result<PathBuf> {
    let uid = rustix::process::geteuid().as_raw().to_string();
    let entry = Command::new("/usr/bin/getent")
        .args(["passwd", &uid])
        .output()?;
    entry
        .status
        .success()
        .then(|| entry.stdout.split(|byte| *byte == b':').nth(5))
        .flatten()
        .map(|home| PathBuf::from(OsString::from_vec(home.to_vec())))
        .filter(|home| home.is_absolute() && home.parent().is_some())
        .ok_or_else(|| io::Error::other("找不到当前用户的主目录"))
}

fn default_directories(home: &Path) -> [PathBuf; 2] {
    [
        home.join(".local/share/oShell"),
        home.join(".config/oShell"),
    ]
}

fn register(registry: &Path, directory: &Path) -> io::Result<()> {
    if !is_app_directory(directory) {
        return Err(io::Error::other("应用目录无效"));
    }
    validate_directory(directory)?;
    fs::create_dir_all(registry)?;
    let bytes = directory.as_os_str().as_bytes();
    let entry = registry.join(format!("{:x}", Sha256::digest(bytes)));
    if !entry.exists() {
        let mut temp = tempfile::NamedTempFile::new_in(registry)?;
        temp.write_all(bytes)?;
        temp.as_file().sync_all()?;
        temp.persist(entry)?;
    }
    Ok(())
}

fn is_app_directory(path: &Path) -> bool {
    path.is_absolute()
        && path.file_name().is_some_and(|name| name == "oShell")
        && !path
            .components()
            .any(|part| part == std::path::Component::ParentDir)
}

fn clean_account(remove: bool) -> io::Result<()> {
    let paths = cleanup_paths(&account_home()?)?;
    remove_credentials(remove)?;
    if remove {
        for path in &paths {
            if let Some(config_home) = path.parent() {
                super::autostart::cleanup_release(config_home)?;
            }
            remove_directory(path)?;
        }
    }
    Ok(())
}

fn cleanup_paths(home: &Path) -> io::Result<Vec<PathBuf>> {
    let [data, config] = default_directories(home);
    validate_directory(&data)?;
    let mut paths = registered_directories(&data.join(REGISTRY))?;
    paths.push(config);
    // Keep the registry available for retries until the other directories are gone.
    paths.retain(|path| path != &data);
    paths.push(data);
    for path in &paths {
        validate_directory(path)?;
    }
    Ok(paths)
}

fn registered_directories(registry: &Path) -> io::Result<Vec<PathBuf>> {
    let entries = match fs::read_dir(registry) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    let mut paths = Vec::new();
    for entry in entries {
        let entry = entry?;
        let name = entry.file_name();
        // A process interrupted during registration can leave a temporary file.
        if name.as_bytes().starts_with(b".tmp") {
            continue;
        }
        if !entry.file_type()?.is_file() {
            return Err(io::Error::other("卸载路径登记文件无效"));
        }
        let bytes = fs::read(entry.path())?;
        let path = PathBuf::from(OsString::from_vec(bytes));
        if !is_app_directory(&path) {
            return Err(io::Error::other("卸载路径登记包含无效的应用目录"));
        }
        paths.push(path);
    }
    Ok(paths)
}

fn remove_directory(path: &Path) -> io::Result<()> {
    validate_directory(path)?;
    match fs::remove_dir_all(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result
            .map_err(|error| io::Error::other(format!("无法清理 {}：{error}", path.display()))),
    }
}

fn validate_directory(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_dir() => Ok(()),
        Ok(_) => Err(io::Error::other(format!(
            "应用目录不是普通目录，请先处理该路径：{}",
            path.display()
        ))),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

fn remove_credentials(remove: bool) -> io::Result<()> {
    let access_error = |error| {
        io::Error::other(format!(
            "无法访问当前用户的钥匙串。请登录桌面并解锁钥匙串后重试。({error})"
        ))
    };
    let keyring = SecretService::connect(EncryptionType::Plain).map_err(access_error)?;
    for service in [
        super::PROFILE.ssh_service,
        super::PROFILE.ai_service,
        super::PROFILE.sync_service,
    ] {
        let attrs = HashMap::from([("service", service)]);
        let entries = keyring.search_items(attrs).map_err(access_error)?;
        if !entries.locked.is_empty() {
            return Err(io::Error::other(
                "oShell 钥匙串条目已锁定。请解锁后重新卸载。",
            ));
        }
        if remove {
            for entry in entries.unlocked {
                entry.delete().map_err(access_error)?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleans_registered_release_paths_and_preserves_other_files() {
        let home = tempfile::tempdir().unwrap();
        let [data, config] = default_directories(home.path());
        let custom = home.path().join("another XDG data dir/oShell");
        let dev = data.with_file_name("oShell-dev");
        for path in [&data, &config, &custom, &dev] {
            fs::create_dir_all(path).unwrap();
            fs::write(path.join("keep-or-remove"), b"fixture").unwrap();
        }
        register(&data.join(REGISTRY), &custom).unwrap();
        fs::create_dir_all(custom.join("tmp")).unwrap();
        fs::write(custom.join("tmp/ssh-trace"), b"aborted connection").unwrap();
        for _ in 0..2 {
            for path in cleanup_paths(home.path()).unwrap() {
                remove_directory(&path).unwrap();
            }
        }
        assert!(!data.exists());
        assert!(!config.exists());
        assert!(!custom.exists());
        assert!(dev.join("keep-or-remove").is_file());
    }

    #[test]
    fn refuses_redirected_application_directories() {
        let home = tempfile::tempdir().unwrap();
        let [data, config] = default_directories(home.path());
        fs::create_dir_all(&data).unwrap();
        fs::create_dir_all(config.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(home.path(), &config).unwrap();
        assert!(cleanup_paths(home.path()).is_err());
        assert!(data.is_dir());
    }
}
