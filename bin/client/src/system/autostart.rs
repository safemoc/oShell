//! Per-user startup entry; never edit another application's startup registration.
const SILENT_ARG: &str = "--autostart-silent";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Startup {
    pub(crate) enabled: bool,
    pub(crate) silent: bool,
}

pub(crate) fn silent_launch() -> bool {
    std::env::args_os().any(|arg| arg == SILENT_ARG)
}

#[cfg(target_os = "linux")]
mod platform {
    use super::{SILENT_ARG, Startup};
    use std::{
        env, fs,
        io::{self, Write},
        path::{Path, PathBuf},
    };

    const MARKER: &str = "X-oShell-Managed=true";

    fn path() -> io::Result<PathBuf> {
        let base = env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .or_else(|| env::home_dir().map(|home| home.join(".config")))
            .ok_or_else(|| io::Error::other("未找到桌面配置目录"))?;
        Ok(base.join("autostart").join(format!(
            "com.safemoc.{}.desktop",
            crate::system::PROFILE.directory
        )))
    }

    fn owned(path: &Path) -> io::Result<Option<String>> {
        match fs::symlink_metadata(path) {
            Ok(info) if info.is_file() && info.len() < 16384 => {
                let contents = fs::read_to_string(path)?;
                if contents.lines().any(|line| line == MARKER) {
                    Ok(Some(contents))
                } else {
                    Err(io::Error::other("同名启动项不是由 oShell 创建，未修改"))
                }
            }
            Ok(_) => Err(io::Error::other("同名启动项不是普通文件，未修改")),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    }

    fn exec_argument(path: &Path) -> io::Result<String> {
        let value = path
            .to_str()
            .filter(|value| !value.chars().any(char::is_control))
            .ok_or_else(|| io::Error::other("程序路径无法用于桌面启动项"))?;
        // Desktop Entry doubles backslashes in string values, then parses Exec quoting.
        let quoted = value
            .replace('%', "%%")
            .replace('\\', "\\\\\\\\")
            .replace('"', "\\\\\"")
            .replace('$', "\\\\$")
            .replace('`', "\\\\`");
        Ok(format!("\"{quoted}\""))
    }

    fn read_at(path: &Path) -> io::Result<Startup> {
        Ok(match owned(path)? {
            None => Startup::default(),
            Some(content) => Startup {
                enabled: !content.lines().any(|line| line == "Hidden=true"),
                silent: content
                    .lines()
                    .find_map(|line| line.strip_prefix("Exec="))
                    .is_some_and(|exec| exec.ends_with(SILENT_ARG)),
            },
        })
    }

    fn save_at(path: &Path, binary: &Path, value: Startup) -> io::Result<()> {
        let existing = owned(path)?.is_some();
        if !value.enabled {
            if existing {
                fs::remove_file(path)?;
            }
            return Ok(());
        }
        let directory = path
            .parent()
            .ok_or_else(|| io::Error::other("未找到启动项目录"))?;
        let exe = exec_argument(binary)?;
        let suffix = if value.silent {
            format!(" {SILENT_ARG}")
        } else {
            String::new()
        };
        fs::create_dir_all(directory)?;
        let mut file = tempfile::NamedTempFile::new_in(directory)?;
        writeln!(
            file,
            "[Desktop Entry]\nType=Application\nName=oShell\nExec={exe}{suffix}\nTerminal=false\n{MARKER}"
        )?;
        file.as_file().sync_all()?;
        if existing {
            file.persist(path).map_err(|error| error.error)?;
        } else {
            file.persist_noclobber(path).map_err(|error| error.error)?;
        }
        Ok(())
    }

    pub(super) fn cleanup_release(config_home: &Path) -> io::Result<()> {
        let entry = config_home.join("autostart/com.safemoc.oShell.desktop");
        let metadata = match fs::symlink_metadata(&entry) {
            Ok(value) => value,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error),
        };
        if metadata.is_file()
            && metadata.len() < 16384
            && fs::read_to_string(&entry)?
                .lines()
                .any(|line| line == MARKER)
        {
            fs::remove_file(entry)?;
        }
        Ok(())
    }

    pub(super) fn get() -> io::Result<Startup> {
        read_at(&path()?)
    }

    pub(super) fn set(value: Startup) -> io::Result<()> {
        save_at(&path()?, &env::current_exe()?, value)
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn uninstall_only_removes_its_release_entry() {
            let dir = tempfile::tempdir().unwrap();
            let autostart = dir.path().join("autostart");
            fs::create_dir(&autostart).unwrap();
            let release = autostart.join("com.safemoc.oShell.desktop");
            let debug = autostart.join("com.safemoc.oShell-dev.desktop");
            fs::write(&release, "unmanaged").unwrap();
            fs::write(&debug, MARKER).unwrap();
            cleanup_release(dir.path()).unwrap();
            assert!(release.exists());
            fs::write(&release, MARKER).unwrap();
            cleanup_release(dir.path()).unwrap();
            assert!(!release.exists());
            assert!(debug.exists());
        }

        #[test]
        fn touches_only_owned_startup_entries_and_keeps_silent_separate() {
            let dir = tempfile::tempdir().unwrap();
            let entry = dir.path().join("autostart/oShell.desktop");
            let binary = Path::new("/opt/My App/100%/oShell");
            assert_eq!(read_at(&entry).unwrap(), Startup::default());
            save_at(
                &entry,
                binary,
                Startup {
                    enabled: true,
                    silent: true,
                },
            )
            .unwrap();
            assert!(
                fs::read_to_string(&entry)
                    .unwrap()
                    .contains("Exec=\"/opt/My App/100%%/oShell\" --autostart-silent")
            );
            assert_eq!(
                read_at(&entry).unwrap(),
                Startup {
                    enabled: true,
                    silent: true
                }
            );
            save_at(
                &entry,
                binary,
                Startup {
                    enabled: true,
                    silent: false,
                },
            )
            .unwrap();
            assert!(!read_at(&entry).unwrap().silent);
            save_at(&entry, binary, Startup::default()).unwrap();
            assert!(!entry.exists());
            fs::write(&entry, "unmanaged").unwrap();
            assert!(save_at(&entry, binary, Startup::default()).is_err());
            assert_eq!(fs::read_to_string(&entry).unwrap(), "unmanaged");
        }
    }
}

pub(crate) fn get() -> std::io::Result<Startup> {
    #[cfg(target_os = "linux")]
    {
        platform::get()
    }
    #[cfg(not(target_os = "linux"))]
    {
        Err(std::io::Error::other("当前系统暂未接入开机启动管理"))
    }
}

pub(crate) fn set(value: Startup) -> std::io::Result<()> {
    #[cfg(target_os = "linux")]
    {
        platform::set(value)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = value;
        Err(std::io::Error::other("当前系统暂未接入开机启动管理"))
    }
}

#[cfg(target_os = "linux")]
pub(crate) fn cleanup_release(config_home: &std::path::Path) -> std::io::Result<()> {
    platform::cleanup_release(config_home)
}
