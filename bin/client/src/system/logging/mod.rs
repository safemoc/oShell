//! Local application diagnostics, not a recording of user activity or terminal contents.
use std::{
    env,
    fs::{self, DirBuilder, File, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicUsize, Ordering},
        mpsc::{self, RecvTimeoutError, SyncSender, TrySendError},
    },
    thread::{self, JoinHandle},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use serde::Serialize;
use uuid::Uuid;

const MAX_BYTES: u64 = 5 * 1024 * 1024;
const ARCHIVES: u8 = 3;
const QUEUE: usize = 512;
static SENDER: Mutex<Option<(Level, SyncSender<Entry>)>> = Mutex::new(None);
static DROPPED: AtomicUsize = AtomicUsize::new(0);

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Serialize)]
#[serde(rename_all = "lowercase")]
enum Level {
    Debug,
    Info,
    Warn,
    Error,
    Off,
}

impl Level {
    fn from_env(value: Option<&str>) -> (Self, bool) {
        match value.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
            Some("debug") => (Self::Debug, true),
            Some("warn") => (Self::Warn, true),
            Some("error") => (Self::Error, true),
            Some("off") => (Self::Off, true),
            Some("info") | None => (Self::Info, true),
            Some(_) => (Self::Info, false),
        }
    }
}

macro_rules! event_catalog {
    ($($name:ident => $level:ident, $scope:literal, $code:literal;)+) => {
        #[derive(Clone, Copy)]
        pub(crate) enum Event { $($name,)+ }
        impl Event {
            fn fields(self) -> (Level, &'static str, &'static str) {
                match self { $(Self::$name => (Level::$level, $scope, $code),)+ }
            }
        }
    }
}

event_catalog! {
    Started => Info, "app", "started";
    Shutdown => Info, "app", "shutdown";
    DesktopFailed => Error, "app", "desktop_failed";
    LogLevelInvalid => Warn, "logging", "invalid_level";
    QueueOverflow => Warn, "logging", "queue_overflow";
    ConfigDefaults => Warn, "config", "using_defaults";
    AppearanceWriteFailed => Warn, "config", "appearance_write_failed";
    FontWriteFailed => Warn, "config", "font_write_failed";
    LocalTerminalOpened => Debug, "terminal", "local_opened";
    LocalTerminalFailed => Warn, "terminal", "local_open_failed";
    SshTerminalStarted => Info, "ssh", "terminal_started";
    SshTestStarted => Info, "ssh", "test_started";
    SshSavedPasswordSent => Info, "ssh", "saved_password_sent";
    SshEnteredPasswordSent => Info, "ssh", "entered_password_sent";
    SshSavedPasswordMissing => Warn, "ssh", "saved_password_missing";
    SshSavedPasswordUnreadable => Warn, "ssh", "saved_password_unreadable";
    SshPasswordPrompt => Info, "ssh", "password_prompt";
    SshPasswordRetry => Warn, "ssh", "password_retry";
    SshAskpassReplyFailed => Warn, "ssh", "askpass_reply_failed";
    SshConnected => Info, "ssh", "connected";
    SshAuthDenied => Warn, "ssh", "authentication_denied";
    SshHostKeyFailed => Warn, "ssh", "host_key_verification_failed";
    SshTestTimedOut => Warn, "ssh", "test_timed_out";
    SshCancelled => Info, "ssh", "cancelled";
    SshFailed => Warn, "ssh", "connection_failed";
    DbConnected => Info, "sql", "connected";
    DbConnectFailed => Warn, "sql", "connection_failed";
    DbQuerySucceeded => Debug, "sql", "query_succeeded";
    DbQueryFailed => Warn, "sql", "query_failed";
    TransferSucceeded => Info, "sftp", "transfer_succeeded";
    TransferFailed => Warn, "sftp", "transfer_failed";
    McpAutoConnect => Info, "mcp", "automatic_connection_started";
    McpRemoteCommand => Info, "mcp", "remote_command_started";
    McpUpload => Info, "mcp", "file_upload_started";
    McpCompleted => Info, "mcp", "action_completed";
    McpFailed => Warn, "mcp", "action_failed";
    McpDenied => Warn, "mcp", "action_denied";
    SyncVerified => Info, "sync", "verification_succeeded";
    SyncFailed => Warn, "sync", "verification_failed";
    HostStoreFailed => Error, "storage", "host_store_open_failed";
}

struct Entry {
    timestamp_ms: u64,
    event: Event,
    dropped: Option<usize>,
    attempt: Option<Uuid>,
}

impl Entry {
    fn new(event: Event) -> Self {
        Self {
            timestamp_ms: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis()
                .min(u64::MAX as u128) as u64,
            event,
            dropped: None,
            attempt: None,
        }
    }

    fn line(&self, session: Uuid) -> Vec<u8> {
        #[derive(Serialize)]
        struct Line<'a> {
            timestamp_ms: u64,
            session: &'a str,
            level: Level,
            target: &'a str,
            event: &'a str,
            #[serde(skip_serializing_if = "Option::is_none")]
            dropped: Option<usize>,
            #[serde(skip_serializing_if = "Option::is_none")]
            attempt: Option<String>,
        }
        let (level, target, event) = self.event.fields();
        let mut line = serde_json::to_vec(&Line {
            timestamp_ms: self.timestamp_ms,
            session: &session.to_string(),
            level,
            target,
            event,
            dropped: self.dropped,
            attempt: self.attempt.map(|id| id.to_string()),
        })
        .expect("fixed diagnostic fields serialize");
        line.push(b'\n');
        line
    }
}

pub(crate) fn record(event: Event) {
    enqueue(event, None);
}

pub(super) fn record_ssh(event: Event, attempt: Uuid) {
    enqueue(event, Some(attempt));
}

/// Correlate the local audit of approved MCP actions without logging command
/// bodies, source paths, credentials, or remote stdout.
pub(crate) fn record_mcp(event: Event, request: Uuid) {
    enqueue(event, Some(request));
}

fn enqueue(event: Event, attempt: Option<Uuid>) {
    if let Ok(state) = SENDER.lock()
        && let Some((level, tx)) = state.as_ref()
        && event.fields().0 >= *level
    {
        let mut entry = Entry::new(event);
        entry.attempt = attempt;
        if let Err(TrySendError::Full(_)) = tx.try_send(entry) {
            DROPPED.fetch_add(1, Ordering::Relaxed);
        }
    }
}

#[must_use]
pub(crate) struct Guard(Option<JoinHandle<()>>);

impl Drop for Guard {
    fn drop(&mut self) {
        if let Some(worker) = self.0.take() {
            if let Ok(mut sender) = SENDER.lock() {
                sender.take();
            }
            let _ = worker.join();
        }
    }
}

pub(crate) fn start() -> Guard {
    let raw = env::var_os("OSHELL_LOG_LEVEL");
    let (level, valid) = Level::from_env(raw.as_deref().and_then(|s| s.to_str()));
    if level == Level::Off {
        return Guard(None);
    }
    let directory = super::storage::data_dir().ok().map(|dir| dir.join("logs"));
    let (tx, rx) = mpsc::sync_channel(QUEUE);
    let worker = thread::Builder::new()
        .name("oshell-logging".into())
        .spawn(move || {
            let session = Uuid::new_v4();
            let mut sink = directory.and_then(|dir| Sink::new(dir, MAX_BYTES, ARCHIVES).ok());
            if sink.is_none() {
                eprintln!("oShell: diagnostic log directory unavailable; using stderr.");
            }
            let mut write = |entry: Entry| {
                let line = entry.line(session);
                if let Some(file) = sink.as_ref() {
                    if file.append(&line).is_ok() {
                        return;
                    }
                    eprintln!("oShell: diagnostic log write failed; using stderr.");
                    sink = None;
                }
                let _ = io::stderr().write_all(&line);
            };
            let overflow = |write: &mut dyn FnMut(Entry)| {
                let dropped = DROPPED.swap(0, Ordering::Relaxed);
                if dropped > 0 && level <= Level::Warn {
                    let mut entry = Entry::new(Event::QueueOverflow);
                    entry.dropped = Some(dropped);
                    write(entry);
                }
            };
            loop {
                match rx.recv_timeout(Duration::from_secs(1)) {
                    Ok(entry) => {
                        overflow(&mut write);
                        write(entry);
                    }
                    Err(RecvTimeoutError::Timeout) => overflow(&mut write),
                    Err(RecvTimeoutError::Disconnected) => {
                        overflow(&mut write);
                        break;
                    }
                }
            }
        });
    match worker {
        Ok(worker) => {
            *SENDER.lock().expect("logger sender") = Some((level, tx));
            if !valid || raw.as_ref().is_some_and(|s| s.to_str().is_none()) {
                record(Event::LogLevelInvalid);
            }
            Guard(Some(worker))
        }
        Err(_) => {
            eprintln!("oShell: diagnostic log worker could not start.");
            Guard(None)
        }
    }
}

struct Sink {
    directory: PathBuf,
    max: u64,
    archives: u8,
}

impl Sink {
    fn new(directory: PathBuf, max: u64, archives: u8) -> io::Result<Self> {
        let mut builder = DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.create(&directory)?;
        if !fs::symlink_metadata(&directory)?.is_dir() {
            return Err(io::Error::other("invalid log directory"));
        }
        Ok(Self {
            directory,
            max,
            archives,
        })
    }

    fn path(&self, number: u8) -> PathBuf {
        self.directory.join(if number == 0 {
            "oshell.log".into()
        } else {
            format!("oshell.log.{number}")
        })
    }

    fn append(&self, line: &[u8]) -> io::Result<()> {
        let lock = open(&self.directory.join("oshell.lock"), false)?;
        // Bounded waiting; never hold a UI thread or hang shutdown on another instance.
        let mut retry = 0;
        loop {
            match lock.try_lock() {
                Ok(()) => break,
                Err(std::fs::TryLockError::WouldBlock) if retry < 10 => {
                    retry += 1;
                    thread::sleep(Duration::from_millis(5));
                }
                Err(error) => return Err(error.into()),
            }
        }
        let active = self.path(0);
        let mut output = open(&active, true)?;
        let size = output.metadata()?.len();
        if size > 0 && size.saturating_add(line.len() as u64) > self.max {
            drop(output);
            remove_if_present(&self.path(self.archives))?;
            for generation in (1..=self.archives).rev() {
                match fs::rename(self.path(generation - 1), self.path(generation)) {
                    Ok(()) => {}
                    Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                    Err(error) => return Err(error),
                }
            }
            output = open(&active, true)?;
        }
        output.write_all(line)
    }
}

fn open(path: &Path, append: bool) -> io::Result<File> {
    match fs::symlink_metadata(path) {
        Ok(meta) if !meta.is_file() => return Err(io::Error::other("invalid diagnostic file")),
        Ok(_) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    let mut options = OpenOptions::new();
    options.create(true).append(append);
    if !append {
        options.read(true).write(true);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)
}

fn remove_if_present(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_log_levels_and_limits_record_fields() {
        assert_eq!(Level::from_env(Some(" WARN ")), (Level::Warn, true));
        assert_eq!(Level::from_env(Some("credential=x")), (Level::Info, false));
        assert_eq!(Level::from_env(Some("off")), (Level::Off, true));
        assert!(Event::DbQuerySucceeded.fields().0 < Level::Info);
        let line = Entry::new(Event::DbQueryFailed).line(Uuid::nil());
        let value: serde_json::Value = serde_json::from_slice(&line).unwrap();
        assert_eq!(value["event"], "query_failed");
        assert_eq!(value["level"], "warn");
        assert_eq!(value.as_object().unwrap().len(), 5);
        assert_eq!(line.last(), Some(&b'\n'));
        let mut entry = Entry::new(Event::SshSavedPasswordUnreadable);
        entry.attempt = Some(Uuid::nil());
        let value: serde_json::Value = serde_json::from_slice(&entry.line(Uuid::nil())).unwrap();
        assert_eq!(value["target"], "ssh");
        assert_eq!(value["event"], "saved_password_unreadable");
        assert_eq!(value["attempt"], Uuid::nil().to_string());
        assert_eq!(value.as_object().unwrap().len(), 6);
    }

    #[test]
    fn rotation_keeps_whole_records_and_bounds_file_count() {
        let root = tempfile::tempdir().unwrap();
        let line = Entry::new(Event::Started).line(Uuid::nil());
        let sink = Sink::new(root.path().join("logs"), line.len() as u64, 3).unwrap();
        for _ in 0..10 {
            sink.append(&line).unwrap();
        }
        for generation in 0..=3 {
            assert_eq!(fs::read(sink.path(generation)).unwrap(), line);
        }
        assert!(!sink.path(4).exists());
    }

    #[test]
    fn rejects_invalid_directory_and_does_not_clobber_it() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("logs");
        fs::write(&path, b"other file").unwrap();
        assert!(Sink::new(path.clone(), 4096, 3).is_err());
        assert_eq!(fs::read(path).unwrap(), b"other file");
    }

    #[test]
    fn serializes_writes_from_multiple_sinks() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("logs");
        let line = Entry::new(Event::Started).line(Uuid::nil());
        thread::scope(|scope| {
            for _ in 0..2 {
                let sink = Sink::new(dir.clone(), MAX_BYTES, ARCHIVES).unwrap();
                let line = &line;
                scope.spawn(move || {
                    for _ in 0..8 {
                        sink.append(line).unwrap();
                    }
                });
            }
        });
        let stream = fs::read(dir.join("oshell.log")).unwrap();
        assert_eq!(stream, line.repeat(16));
    }
}
