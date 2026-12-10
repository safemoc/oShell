use std::{env, fs, io, path::PathBuf, time::Duration};

use rusqlite::Connection;

pub(crate) mod hosts;
pub(crate) mod sql_workspace;

fn open(filename: &str) -> Result<Connection, Box<dyn std::error::Error>> {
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
    let directory = base
        .ok_or_else(|| io::Error::other("找不到应用数据目录"))?
        .join("oShell");
    fs::create_dir_all(&directory)?;
    let connection = Connection::open(directory.join(filename))?;
    connection.busy_timeout(Duration::from_millis(250))?;
    Ok(connection)
}
