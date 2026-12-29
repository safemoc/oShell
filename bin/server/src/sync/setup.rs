//! Native interactive setup and strict, non-executable ENV loading.
use std::{
    collections::BTreeMap,
    env,
    ffi::{OsStr, OsString},
    fs::{self, OpenOptions},
    io::{self, IsTerminal, Write},
    net::{IpAddr, SocketAddr},
    path::{Path, PathBuf},
};

use super::{Startup, auth};
use rand::{RngCore, rngs::OsRng};

pub(super) const DEFAULT_CONFIG: &str = "sync.env";
const AUTH_KEYS: [&str; 5] = [
    "OSHELL_SYNC_PROTOCOL_VERSION",
    "OSHELL_SYNC_KDF",
    "OSHELL_SYNC_AUTH_SALT",
    "OSHELL_SYNC_VERIFIER",
    "OSHELL_SYNC_SYNC_INSTANCE_ID",
];

#[derive(Default)]
pub(super) struct Values(BTreeMap<String, OsString>);

impl Values {
    pub(super) fn from_environment() -> Self {
        Self(
            env::vars_os()
                .filter_map(|(key, val)| {
                    let key = key.into_string().ok()?;
                    key.starts_with("OSHELL_SYNC_").then_some((key, val))
                })
                .collect(),
        )
    }

    pub(super) fn has_authentication(&self) -> bool {
        AUTH_KEYS.iter().any(|name| self.0.contains_key(*name))
    }

    pub(super) fn get_os(&self, name: &str) -> Option<&OsStr> {
        self.0.get(name).map(OsString::as_os_str)
    }

    pub(super) fn get(&self, name: &str) -> Startup<Option<&str>> {
        self.get_os(name)
            .map(|v| v.to_str().ok_or("Sync configuration must be valid UTF-8"))
            .transpose()
    }

    pub(super) fn required(&self, name: &'static str) -> Startup<&str> {
        self.get(name)?.ok_or(name)
    }

    pub(super) fn read(path: &Path) -> Startup<Self> {
        let metadata = fs::metadata(path).map_err(|_| "Could not access sync ENV configuration")?;
        if !metadata.is_file() || metadata.len() > 64 * 1024 {
            return Err("Sync ENV configuration must be a regular file no larger than 64 KiB");
        }
        let text = zeroize::Zeroizing::new(
            fs::read_to_string(path).map_err(|_| "Could not read sync ENV configuration")?,
        );
        let mut values = Self::parse(&text)?;
        // Older provision files have no DB entry. A directly loaded config
        // must find its adjacent snapshot even when launched from another cwd.
        if values.get_os("OSHELL_SYNC_DB").is_none() {
            let parent = path
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or_else(|| Path::new("."));
            values.0.insert(
                "OSHELL_SYNC_DB".into(),
                absolute(parent)?
                    .join("oshell-sync.sqlite3")
                    .into_os_string(),
            );
        }
        Ok(values)
    }

    fn parse(text: &str) -> Startup<Self> {
        let mut values = Self::default();
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
                continue;
            }
            let (key, raw) = line
                .split_once('=')
                .ok_or("Invalid sync ENV configuration line")?;
            let key = key.trim();
            if !key.starts_with("OSHELL_SYNC_")
                || !key
                    .bytes()
                    .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == b'_')
            {
                return Err("Invalid sync ENV configuration key");
            }
            let raw = raw.trim();
            let value = if raw.starts_with('"') {
                let quoted = raw
                    .strip_prefix('"')
                    .and_then(|v| v.strip_suffix('"'))
                    .ok_or("Unclosed quoted sync ENV value")?;
                let mut value = String::new();
                let mut chars = quoted.chars();
                while let Some(c) = chars.next() {
                    match c {
                        '\\' => match chars.next() {
                            Some(next @ ('\\' | '"')) => value.push(next),
                            _ => return Err("Unsupported sync ENV quoted escape"),
                        },
                        '"' => return Err("Unescaped quote in sync ENV value"),
                        _ => value.push(c),
                    }
                }
                value
            } else if raw.starts_with('\'') {
                raw.strip_prefix('\'')
                    .and_then(|v| v.strip_suffix('\''))
                    .ok_or("Unclosed quoted sync ENV value")?
                    .to_owned()
            } else {
                raw.to_owned()
            };
            if value.chars().any(char::is_control)
                || values.0.insert(key.to_owned(), value.into()).is_some()
            {
                return Err("Invalid or duplicate sync ENV value");
            }
        }
        Ok(values)
    }
}

pub(super) fn terminal_available() -> bool {
    io::stdin().is_terminal() && io::stderr().is_terminal()
}

/// When no explicit config was requested, preserve existing service
/// deployments that already pass all authentication values in the environment.
pub(super) fn startup_values(path: Option<&Path>) -> Startup<Values> {
    if path.is_none() {
        let inherited = Values::from_environment();
        if inherited.has_authentication() {
            return Ok(inherited);
        }
    }
    let path = path.unwrap_or_else(|| Path::new(DEFAULT_CONFIG));
    match fs::symlink_metadata(path) {
        Ok(_) => Values::read(path),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            if !terminal_available() {
                return Err(
                    "Missing sync configuration; run oshell-server setup in an interactive terminal first",
                );
            }
            setup(path)?;
            Values::read(path)
        }
        Err(_) => Err("Could not access sync ENV configuration"),
    }
}

fn prompt(label: &str, default: &str) -> Startup<String> {
    eprint!("{label} [{default}]: ");
    io::stderr()
        .flush()
        .map_err(|_| "Could not display setup prompt")?;
    let mut response = String::new();
    let count = io::stdin()
        .read_line(&mut response)
        .map_err(|_| "Could not read setup response")?;
    if count == 0 {
        return Err("Setup cancelled before a response was received");
    }
    let response = response.trim();
    Ok(if response.is_empty() {
        default.to_owned()
    } else {
        response.to_owned()
    })
}

fn absolute(path: &Path) -> Startup<PathBuf> {
    if path.is_absolute() {
        Ok(path.to_owned())
    } else {
        Ok(env::current_dir()
            .map_err(|_| "Could not determine current directory")?
            .join(path))
    }
}

pub(super) fn setup(path: &Path) -> Startup<()> {
    if !terminal_available() {
        return Err("Run setup in an interactive terminal");
    }
    let path = absolute(path)?;
    match fs::symlink_metadata(&path) {
        Ok(_) => return Err("Sync configuration already exists; will not overwrite"),
        Err(e) if e.kind() == io::ErrorKind::NotFound => (),
        Err(_) => return Err("Could not access sync ENV configuration"),
    }
    let parent = path.parent().ok_or("Invalid sync ENV configuration path")?;
    let default_data = parent.to_str().ok_or("Setup paths must be valid UTF-8")?;
    eprintln!("oShell Server – first-run setup");
    eprintln!("Configuration file: {}", path.display());
    let ip = loop {
        match prompt(
            "Listen IP (use a private interface or loopback)",
            "127.0.0.1",
        )?
        .parse::<IpAddr>()
        {
            Ok(ip) => break ip,
            Err(_) => eprintln!("Enter a valid IPv4 or IPv6 address."),
        }
    };
    let port = loop {
        match prompt("Listen port", "9797")?.parse::<u16>() {
            Ok(port) if port != 0 => break port,
            _ => eprintln!("Enter a port from 1 to 65535."),
        }
    };
    let data = loop {
        let data = absolute(Path::new(&prompt("Data directory", default_data)?))?;
        let db = data.join("oshell-sync.sqlite3");
        if fs::symlink_metadata(&db).is_ok() {
            eprintln!(
                "An existing database was found there. Restore its original sync.env, or choose a different directory."
            );
            continue;
        }
        if data.is_dir() || !data.exists() {
            break data;
        }
        eprintln!("Data directory must be a directory.");
    };
    let db = data.join("oshell-sync.sqlite3");
    let db = db.to_str().ok_or("Setup paths must be valid UTF-8")?;
    let db = quoted_env(db)?;
    // Create directories only after validating every non-secret input.
    fs::create_dir_all(parent).map_err(|_| "Could not create configuration directory")?;
    fs::create_dir_all(&data).map_err(|_| "Could not create data directory")?;
    let addr = SocketAddr::new(ip, port);
    auth::provision_with_settings(
        &path,
        &format!("OSHELL_SYNC_BIND={addr}\nOSHELL_SYNC_DB={db}\n"),
    )?;
    eprintln!("Saved configuration: {}", path.display());
    Ok(())
}

fn quoted_env(value: &str) -> Startup<String> {
    if value.chars().any(char::is_control) {
        return Err("Setup paths cannot contain control characters");
    }
    Ok(format!(
        "\"{}\"",
        value.replace('\\', "\\\\").replace('"', "\\\"")
    ))
}

/// Write into a private sibling, sync it, then publish it atomically using a
/// no-overwrite hard link. In contrast to rename(), this cannot replace another
/// process's existing config (including a symlink or a concurrent setup).
pub(super) fn write_new(path: &Path, content: &[u8]) -> Startup<()> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let mut random = [0u8; 16];
    OsRng
        .try_fill_bytes(&mut random)
        .map_err(|_| "Could not generate temporary filename")?;
    let temp = parent.join(format!(
        ".oshell-sync-{:032x}.tmp",
        u128::from_ne_bytes(random)
    ));
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options
        .open(&temp)
        .map_err(|_| "Could not create temporary configuration file")?;
    let result = file.write_all(content).and_then(|_| file.sync_all());
    drop(file);
    let result = result
        .map_err(|_| "Could not write configuration file")
        .and_then(|_| {
            fs::hard_link(&temp, path)
                .map_err(|_| "Could not create new ENV file (will not overwrite)")
        });
    let _ = fs::remove_file(&temp);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn env_roundtrips_without_executing_or_interpolating() {
        let path = r#"C:\A folder\"db"$HOME`literal`"#;
        let raw = format!(
            "# comment\nOSHELL_SYNC_BIND=127.0.0.1:9797\nOSHELL_SYNC_DB={}\n",
            quoted_env(path).unwrap()
        );
        let values = Values::parse(&raw).unwrap();
        assert_eq!(values.get("OSHELL_SYNC_DB").unwrap(), Some(path));
        assert_eq!(
            values.get("OSHELL_SYNC_BIND").unwrap(),
            Some("127.0.0.1:9797")
        );
        assert!(Values::parse("OSHELL_SYNC_BIND=one\nOSHELL_SYNC_BIND=two").is_err());
        assert!(Values::parse("export OSHELL_SYNC_BIND=one").is_err());
        assert!(Values::parse("OSHELL_SYNC_BIND=\"unclosed").is_err());
    }

    #[test]
    fn config_publish_never_overwrites() {
        let mut bytes = [0u8; 16];
        OsRng.fill_bytes(&mut bytes);
        let dir =
            env::temp_dir().join(format!("oshell-config-{:032x}", u128::from_ne_bytes(bytes)));
        fs::create_dir(&dir).unwrap();
        let file = dir.join("sync.env");
        assert!(write_new(&file, b"OSHELL_SYNC_BIND=127.0.0.1:9797\n").is_ok());
        assert!(write_new(&file, b"overwrite").is_err());
        assert_eq!(
            fs::read_to_string(&file).unwrap(),
            "OSHELL_SYNC_BIND=127.0.0.1:9797\n"
        );
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        assert_eq!(
            Values::read(&file).unwrap().get_os("OSHELL_SYNC_DB"),
            Some(dir.join("oshell-sync.sqlite3").as_os_str())
        );
        assert!(Values::read(&dir).is_err());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&file).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
        fs::remove_dir_all(dir).unwrap();
    }
}
