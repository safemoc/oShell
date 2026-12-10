//! 只读文件浏览与未来的远程传输。
pub(crate) mod sftp;
use std::{
    fs, io,
    path::{Path, PathBuf},
    time::SystemTime,
};

const ENTRY_LIMIT: usize = 5_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Folder,
    File,
    Link,
    Other,
}

#[derive(Debug, Clone)]
pub(crate) struct Entry {
    pub path: PathBuf,
    pub name: String,
    pub kind: Kind,
    pub bytes: Option<u64>,
    pub modified: Option<SystemTime>,
}

#[derive(Debug, Clone)]
pub(crate) struct Listing {
    pub entries: Vec<Entry>,
    pub limited: bool,
    pub skipped: usize,
}

pub(crate) fn home() -> PathBuf {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_else(|| PathBuf::from("."))
}

pub(crate) fn list(path: &Path) -> io::Result<Listing> {
    let mut entries = Vec::new();
    let mut paths = fs::read_dir(path)?;
    let mut skipped = 0;
    for result in paths.by_ref().take(ENTRY_LIMIT) {
        let Ok(entry) = result else {
            skipped += 1;
            continue;
        };
        let Ok(ty) = entry.file_type() else {
            skipped += 1;
            continue;
        };
        let kind = if ty.is_dir() {
            Kind::Folder
        } else if ty.is_file() {
            Kind::File
        } else if ty.is_symlink() {
            Kind::Link
        } else {
            Kind::Other
        };
        let metadata = entry.metadata().ok();
        entries.push(Entry {
            path: entry.path(),
            name: entry.file_name().to_string_lossy().into_owned(),
            kind,
            bytes: if kind == Kind::File {
                metadata.as_ref().map(fs::Metadata::len)
            } else {
                None
            },
            modified: metadata.and_then(|m| m.modified().ok()),
        });
    }
    entries.sort_by_cached_key(|e| {
        (
            e.kind != Kind::Folder,
            e.name.to_lowercase(),
            e.path.clone(),
        )
    });
    Ok(Listing {
        entries,
        skipped,
        limited: paths.next().is_some(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn lists_folders_first_and_never_reads_contents() {
        let tmp = tempfile::tempdir().unwrap();
        fs::write(tmp.path().join("A file.txt"), b"hello").unwrap();
        fs::create_dir(tmp.path().join("中文 文件夹")).unwrap();
        fs::write(
            tmp.path().join("中文 文件夹").join("private.txt"),
            b"unread",
        )
        .unwrap();
        let result = list(tmp.path()).unwrap();
        assert_eq!(result.entries.len(), 2);
        assert_eq!(result.entries[0].kind, Kind::Folder);
        assert_eq!(result.entries[1].bytes, Some(5));
        assert_eq!(result.entries[1].name, "A file.txt");
        assert!(list(&result.entries[1].path).is_err());
    }
}
