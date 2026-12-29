//! Explicit desktop release removal. Never operate on developer profiles or user-owned keys.
use std::{
    fs, io,
    path::{Component, Path},
};

#[cfg(any(windows, target_os = "macos"))]
pub(crate) fn start() -> io::Result<Option<fs::File>> {
    let action = std::env::args_os().nth(1);
    let requested = action.as_deref().is_some_and(|value| {
        if cfg!(windows) {
            value == "--remove-uninstall-data"
        } else {
            value == "--uninstall"
        }
    });
    if cfg!(debug_assertions) {
        return if requested {
            Err(io::Error::other("Debug 数据不能由卸载程序清理。"))
        } else {
            Ok(None)
        };
    }

    let executable = std::env::current_exe()?.canonicalize()?;
    #[cfg(target_os = "macos")]
    {
        if !requested {
            let lock = fs::File::open(&executable)?;
            lock.try_lock_shared()
                .map_err(|_| io::Error::other("oShell 正在卸载。"))?;
            return Ok(Some(lock));
        }
        let home =
            std::env::home_dir().ok_or_else(|| io::Error::other("无法定位当前用户主目录。"))?;
        let bundle = executable
            .ancestors()
            .nth(3)
            .filter(|p| verified_app(p, &home))
            .filter(|p| executable == p.join("Contents/MacOS/oShell"))
            .ok_or_else(|| io::Error::other("请从 Applications 中安装的 oShell 执行卸载。"))?;
        let lock = fs::File::open(&executable)?;
        lock.try_lock()
            .map_err(|_| io::Error::other("请先退出正在运行的 oShell。"))?;
        clean_data(&executable)?;
        fs::remove_dir_all(bundle)?;
        println!("oShell 的应用、本机 Release 数据和凭据已移除。");
        std::process::exit(0);
    }

    #[cfg(windows)]
    {
        if requested {
            clean_data(&executable)?;
            std::process::exit(0);
        }
        Ok(None)
    }
}

#[cfg(any(windows, target_os = "macos"))]
fn clean_data(executable: &Path) -> io::Result<()> {
    let data = super::storage::data_dir()?;
    let config = crate::config::config_path()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .ok_or_else(|| io::Error::other("找不到 oShell release 配置目录。"))?;
    validate_root(&data)?;
    validate_root(&config)?;
    remove_credentials()?;
    for dir in [&data, &config] {
        if !dir.try_exists()? {
            continue;
        }
        let canonical = dir.canonicalize()?;
        clean_legacy_install(dir)?;
        if !executable.starts_with(&canonical) {
            match fs::remove_dir(dir) {
                Ok(()) => {}
                Err(e) if e.kind() == io::ErrorKind::DirectoryNotEmpty => {}
                Err(e) => return Err(e),
            }
        }
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn verified_app(bundle: &Path, home: &Path) -> bool {
    bundle.file_name().is_some_and(|name| name == "oShell.app")
        && bundle
            .parent()
            .is_some_and(|d| d == Path::new("/Applications") || d == home.join("Applications"))
        && fs::symlink_metadata(bundle).is_ok_and(|m| m.is_dir() && !m.file_type().is_symlink())
}

fn redirected(entry: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if entry.file_attributes() & 0x400 != 0 {
            return true;
        }
    }
    entry.file_type().is_symlink()
}

fn validate_root(root: &Path) -> io::Result<()> {
    if !root.is_absolute()
        || root.file_name().is_none_or(|name| name != "oShell")
        || root
            .components()
            .any(|component| component == Component::ParentDir)
    {
        return Err(io::Error::other("不是 oShell 正式版数据目录。"));
    }
    match fs::symlink_metadata(root) {
        Ok(entry) if entry.is_dir() && !redirected(&entry) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
        _ => Err(io::Error::other("拒绝移除被重定向的应用目录。")),
    }
}

// Remove only app-owned data. This also protects binaries in the old Windows
// installation folder and any unrelated files placed next to the application.
fn clean_legacy_install(root: &Path) -> io::Result<()> {
    for name in [
        "hosts.sqlite3",
        "sql-workspace.sqlite3",
        "workspace.sqlite3",
    ] {
        for suffix in ["", "-wal", "-shm", "-journal"] {
            remove_owned(&root.join(format!("{name}{suffix}")), false)?;
        }
    }
    for name in ["config.toml", "sync-endpoint.toml", "sync-auto.toml"] {
        remove_owned(&root.join(name), false)?;
    }
    remove_owned(&root.join("sync-auto-state.json"), false)?;
    for name in ["logs", "tmp"] {
        remove_owned(&root.join(name), true)?;
    }
    Ok(())
}

fn remove_owned(path: &Path, directory: bool) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
        Ok(entry) if !redirected(&entry) && directory && entry.is_dir() => fs::remove_dir_all(path),
        Ok(entry) if !redirected(&entry) && !directory && entry.is_file() => fs::remove_file(path),
        _ => Err(io::Error::other("应用数据路径类型不正确，未递归处理。")),
    }
}

#[cfg(target_os = "macos")]
fn remove_credentials() -> io::Result<()> {
    use security_framework::item::{ItemClass, ItemSearchOptions};
    for service in [
        super::PROFILE.ssh_service,
        super::PROFILE.ai_service,
        super::PROFILE.sync_service,
    ] {
        match ItemSearchOptions::new()
            .class(ItemClass::generic_password())
            .service(service)
            .delete()
        {
            Ok(()) => {}
            Err(error) if error.code() == -25300 => {} // errSecItemNotFound
            Err(error) => {
                return Err(io::Error::other(format!(
                    "无法清除 oShell 钥匙串凭据：{error}"
                )));
            }
        }
    }
    Ok(())
}

#[cfg(any(windows, test))]
fn owned_windows_target(target: &str) -> bool {
    target == "openai-api-key.com.safemoc.oshell.ai"
        || target == "anthropic-api-key.com.safemoc.oshell.ai"
        || target == "auto-sync-phrase.com.safemoc.oshell.sync"
        || target
            .strip_suffix(".com.safemoc.oshell.ssh")
            .is_some_and(|account| uuid::Uuid::parse_str(account).is_ok())
}

#[cfg(windows)]
fn remove_credentials() -> io::Result<()> {
    use std::{ffi::c_void, ptr};
    use windows_sys::Win32::Security::Credentials::{
        CRED_TYPE_GENERIC, CREDENTIALW, CredDeleteW, CredEnumerateW, CredFree,
    };
    const NOT_FOUND: i32 = 1168;
    struct Buffer(*mut *mut CREDENTIALW);
    impl Drop for Buffer {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe { CredFree(self.0.cast::<c_void>()) };
            }
        }
    }
    let mut buffer = Buffer(ptr::null_mut());
    let mut count = 0;
    if unsafe { CredEnumerateW(ptr::null(), 0, &mut count, &mut buffer.0) } == 0 {
        let error = io::Error::last_os_error();
        return if error.raw_os_error() == Some(NOT_FOUND) {
            Ok(())
        } else {
            Err(error)
        };
    }
    for index in 0..count as usize {
        let credential = unsafe { &**buffer.0.add(index) };
        let name = credential.TargetName;
        if credential.Type != CRED_TYPE_GENERIC || name.is_null() {
            continue;
        }
        let mut n = 0;
        while n < 32768 && unsafe { *name.add(n) } != 0 {
            n += 1;
        }
        if n == 32768 {
            continue;
        }
        let name_utf16 = unsafe { std::slice::from_raw_parts(name, n) };
        let Ok(target) = String::from_utf16(name_utf16) else {
            continue;
        };
        if owned_windows_target(&target) && unsafe { CredDeleteW(name, CRED_TYPE_GENERIC, 0) } == 0
        {
            let error = io::Error::last_os_error();
            if error.raw_os_error() != Some(NOT_FOUND) {
                return Err(error);
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn legacy_cleanup_preserves_installation_and_external_files() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("oShell");
        fs::create_dir(&root).unwrap();
        fs::create_dir(root.join("logs")).unwrap();
        for name in [
            "hosts.sqlite3",
            "hosts.sqlite3-wal",
            "config.toml",
            "oShell.exe",
            "external.pem",
        ] {
            fs::write(root.join(name), b"fixture").unwrap();
        }
        validate_root(&root).unwrap();
        assert!(validate_root(&root.with_file_name("oShell-dev")).is_err());
        clean_legacy_install(&root).unwrap();
        clean_legacy_install(&root).unwrap();
        for name in ["hosts.sqlite3", "hosts.sqlite3-wal", "config.toml", "logs"] {
            assert!(!root.join(name).exists());
        }
        assert!(root.join("oShell.exe").is_file() && root.join("external.pem").is_file());
    }
    #[test]
    fn credential_matcher_never_selects_debug_or_other_apps() {
        let id = uuid::Uuid::new_v4();
        assert!(owned_windows_target(&format!(
            "{id}.com.safemoc.oshell.ssh"
        )));
        assert!(owned_windows_target("openai-api-key.com.safemoc.oshell.ai"));
        assert!(owned_windows_target(
            "anthropic-api-key.com.safemoc.oshell.ai"
        ));
        assert!(owned_windows_target(
            "auto-sync-phrase.com.safemoc.oshell.sync"
        ));
        assert!(!owned_windows_target(&format!(
            "{id}.com.safemoc.oshell.dev.ssh"
        )));
        assert!(!owned_windows_target("user.com.safemoc.oshell.ssh"));
        assert!(!owned_windows_target(
            "anthropic-api-key.com.safemoc.oshell.dev.ai"
        ));
        assert!(!owned_windows_target(
            "auto-sync-phrase.com.safemoc.oshell.dev.sync"
        ));
    }
    #[cfg(unix)]
    #[test]
    fn redirect_refuses_app_symlink() {
        let temp = tempfile::tempdir().unwrap();
        let fake = temp.path().join("oShell");
        std::os::unix::fs::symlink(temp.path(), &fake).unwrap();
        assert!(validate_root(&fake).is_err());
    }
}
