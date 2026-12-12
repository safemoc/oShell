//! 本机文件管理与 SFTP 传输。
pub(crate) mod sftp;
use std::{
    fs, io,
    path::{Component, Path, PathBuf},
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

/// Rename a single local directory entry without overwriting an existing path.
pub(crate) fn rename_local(source: &Path, name: &str) -> io::Result<PathBuf> {
    let mut components = Path::new(name).components();
    let safe_component = matches!(components.next(), Some(Component::Normal(value)) if value == name)
        && components.next().is_none();
    if !safe_component || name.trim().is_empty() || name.contains(['/', '\\', '\0']) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "请输入单个有效文件名",
        ));
    }
    #[cfg(windows)]
    if name.ends_with([' ', '.']) || name.contains([':', '*', '?', '"', '<', '>', '|']) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "请输入单个有效文件名",
        ));
    }

    let target = source.with_file_name(name);
    if source != target {
        rename_no_replace(source, &target)?;
    }
    Ok(target)
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn rename_no_replace(source: &Path, target: &Path) -> io::Result<()> {
    use rustix::fs::{CWD, RenameFlags, renameat_with};
    renameat_with(CWD, source, CWD, target, RenameFlags::NOREPLACE).map_err(Into::into)
}

#[cfg(windows)]
fn rename_no_replace(source: &Path, target: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::MoveFileW;
    let utf16 = |path: &Path| {
        path.as_os_str()
            .encode_wide()
            .chain([0])
            .collect::<Vec<_>>()
    };
    let source = utf16(source);
    let target = utf16(target);
    // Both arrays are valid NUL-terminated paths for the duration of the call.
    if unsafe { MoveFileW(source.as_ptr(), target.as_ptr()) } != 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
fn rename_no_replace(_source: &Path, _target: &Path) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "当前系统不支持不覆盖重命名",
    ))
}

/// Delete a single entry without following links or recursing into directories.
pub(crate) fn delete_local(path: &Path) -> io::Result<()> {
    let kind = fs::symlink_metadata(path)?.file_type();
    #[cfg(windows)]
    {
        use std::os::windows::fs::FileTypeExt;
        if kind.is_symlink_dir() {
            return fs::remove_dir(path);
        }
    }
    if kind.is_dir() {
        fs::remove_dir(path).map_err(|error| {
            if error.kind() == io::ErrorKind::DirectoryNotEmpty {
                io::Error::new(error.kind(), "不能删除非空目录")
            } else {
                error
            }
        })
    } else if kind.is_file() || kind.is_symlink() {
        fs::remove_file(path)
    } else {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "不支持删除这种文件类型",
        ))
    }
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
    #[test]
    fn rename_is_atomic_no_replace_and_requires_a_basename() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("initial.txt");
        let other = tmp.path().join("reserved.txt");
        fs::write(&file, "initial").unwrap();
        fs::write(&other, "reserved").unwrap();
        for name in [
            "../escape",
            "/",
            "..",
            ".",
            "sub/file",
            "",
            " ",
            "sub\\file",
            "bad\0name",
        ] {
            assert_eq!(
                rename_local(&file, name).unwrap_err().kind(),
                io::ErrorKind::InvalidInput
            );
        }
        assert_eq!(
            rename_local(&file, "reserved.txt").unwrap_err().kind(),
            io::ErrorKind::AlreadyExists
        );
        assert_eq!(fs::read_to_string(&other).unwrap(), "reserved");
        let renamed = rename_local(&file, "新 文件.txt").unwrap();
        assert!(!file.exists());
        assert_eq!(fs::read_to_string(renamed).unwrap(), "initial");
    }

    #[test]
    fn delete_never_recurses() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("keep");
        let child = dir.join("child.txt");
        fs::create_dir(&dir).unwrap();
        fs::write(&child, "keep").unwrap();
        assert!(delete_local(&dir).is_err());
        assert_eq!(fs::read_to_string(&child).unwrap(), "keep");
        delete_local(&child).unwrap();
        delete_local(&dir).unwrap();
        assert!(!dir.exists());
    }

    #[cfg(unix)]
    #[test]
    fn deleting_symlink_leaves_target_untouched() {
        use std::os::unix::fs::symlink;
        let tmp = tempfile::tempdir().unwrap();
        let target = tmp.path().join("target");
        let target_file = target.join("file");
        let link = tmp.path().join("link");
        fs::create_dir(&target).unwrap();
        fs::write(&target_file, "preserve").unwrap();
        symlink(&target, &link).unwrap();
        delete_local(&link).unwrap();
        assert!(!link.exists());
        assert_eq!(fs::read_to_string(target_file).unwrap(), "preserve");
    }
}
