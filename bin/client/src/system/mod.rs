pub(crate) mod autostart;
pub(crate) mod background;
pub(crate) mod credentials;
pub(crate) mod database;
#[cfg(target_os = "linux")]
pub(crate) mod debian;
pub(crate) mod file_dialog;
pub(crate) mod logging;
pub(crate) mod ssh;
pub(crate) mod storage;
pub(crate) mod terminal;
pub(crate) mod transfer;
#[cfg(any(windows, target_os = "macos", test))]
pub(crate) mod uninstall;

fn temporary_directory() -> std::path::PathBuf {
    #[cfg(target_os = "linux")]
    if let Some(directory) = debian::TEMP_DIRECTORY.get() {
        return directory.clone();
    }
    #[cfg(any(windows, target_os = "macos"))]
    if let Ok(data) = storage::data_dir() {
        let directory = data.join("tmp");
        if std::fs::create_dir_all(&directory).is_ok() {
            return directory;
        }
    }
    std::env::temp_dir()
}

pub(crate) struct StorageProfile {
    pub(crate) directory: &'static str,
    pub(crate) ssh_service: &'static str,
    pub(crate) ai_service: &'static str,
    pub(crate) sync_service: &'static str,
}

// Keep files and keyring entries in the same build profile.
pub(crate) const PROFILE: StorageProfile = if cfg!(debug_assertions) {
    StorageProfile {
        directory: "oShell-dev",
        ssh_service: "com.safemoc.oshell.dev.ssh",
        ai_service: "com.safemoc.oshell.dev.ai",
        sync_service: "com.safemoc.oshell.dev.sync",
    }
} else {
    StorageProfile {
        directory: "oShell",
        ssh_service: "com.safemoc.oshell.ssh",
        ai_service: "com.safemoc.oshell.ai",
        sync_service: "com.safemoc.oshell.sync",
    }
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_and_keyring_use_the_same_build_profile() {
        let (directory, service) = if cfg!(debug_assertions) {
            ("oShell-dev", "com.safemoc.oshell.dev")
        } else {
            ("oShell", "com.safemoc.oshell")
        };
        assert!(storage::data_dir().unwrap().ends_with(directory));
        let config = crate::config::config_path().unwrap();
        assert!(config.ends_with(std::path::Path::new(directory).join("config.toml")));
        assert_eq!(PROFILE.ssh_service, format!("{service}.ssh"));
        assert_eq!(PROFILE.ai_service, format!("{service}.ai"));
        assert_eq!(PROFILE.sync_service, format!("{service}.sync"));
    }
}
