use std::{env, fs, io, path::PathBuf, time::Duration};

use rusqlite::Connection;

pub(crate) mod hosts;
pub(crate) mod sql_workspace;

pub(super) fn data_dir() -> io::Result<PathBuf> {
    let base = if cfg!(windows) {
        env::var_os("LOCALAPPDATA").map(PathBuf::from)
    } else if cfg!(target_os = "macos") {
        env::home_dir().map(|home| home.join("Library/Application Support"))
    } else {
        env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .or_else(|| env::home_dir().map(|home| home.join(".local/share")))
    };
    base.filter(|base| base.is_absolute())
        .map(|base| base.join(super::PROFILE.directory))
        .ok_or_else(|| io::Error::other("找不到应用数据目录"))
}

fn open(filename: &str) -> Result<Connection, Box<dyn std::error::Error>> {
    let directory = data_dir()?;
    fs::create_dir_all(&directory)?;
    let connection = Connection::open(directory.join(filename))?;
    connection.busy_timeout(Duration::from_millis(250))?;
    Ok(connection)
}

pub(crate) mod workspace_state;
