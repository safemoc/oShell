//! A bounded SFTP v3 client over an already authenticated OpenSSH multiplex socket.
use super::{ENTRY_LIMIT, Kind};
use crate::system::ssh::Endpoint;
use std::{
    io,
    path::PathBuf,
    process::Stdio,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::{
    fs::{self, File},
    io::{AsyncReadExt, AsyncWriteExt},
    process::{Child, ChildStdin, ChildStdout, Command},
    time::timeout,
};
use uuid::Uuid;

const MAX_PACKET: usize = 256 * 1024;
const CHUNK: usize = 32 * 1024;
const MAX_BYTES: u64 = 1024 * 1024 * 1024;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(8);
const TRANSFER_TIMEOUT: Duration = Duration::from_secs(300);
const STATUS: u8 = 101;
const HANDLE: u8 = 102;
const DATA: u8 = 103;
const NAME: u8 = 104;
const ATTRS: u8 = 105;
const EXISTS: u32 = 11;

#[derive(Clone)]
pub(crate) struct Target {
    pub socket: PathBuf,
    pub endpoint: Endpoint,
    shared: Option<std::sync::Arc<tokio::sync::Mutex<Client>>>,
    route: crate::system::ssh::Route,
}
impl std::fmt::Debug for Target {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SftpTarget(..)")
    }
}
impl Target {
    pub(crate) fn multiplexed(socket: PathBuf, endpoint: Endpoint) -> Self {
        Self {
            socket,
            endpoint,
            shared: None,
            route: Default::default(),
        }
    }
    pub(crate) fn independent(&self) -> bool {
        self.shared.is_some()
    }

    pub(crate) fn matches_route(
        &self,
        endpoint: &Endpoint,
        route: &crate::system::ssh::Route,
    ) -> bool {
        &self.endpoint == endpoint && &self.route == route
    }

    async fn open(self) -> io::Result<ClientLease> {
        if let Some(shared) = self.shared {
            let client = shared.lock_owned().await;
            if client.request_in_flight {
                return Err(failure("SFTP 通道已失步，请断开后重连"));
            }
            return Ok(ClientLease::Shared(client));
        }
        Ok(ClientLease::Owned(Client::connect(self).await?))
    }
}

enum ClientLease {
    Owned(Client),
    Shared(tokio::sync::OwnedMutexGuard<Client>),
}
impl std::ops::Deref for ClientLease {
    type Target = Client;
    fn deref(&self) -> &Client {
        match self {
            Self::Owned(c) => c,
            Self::Shared(c) => c,
        }
    }
}
impl std::ops::DerefMut for ClientLease {
    fn deref_mut(&mut self) -> &mut Client {
        match self {
            Self::Owned(c) => c,
            Self::Shared(c) => c,
        }
    }
}

pub(crate) async fn open_independent<F>(
    endpoint: Endpoint,
    route: crate::system::ssh::Route,
    credential: crate::system::credentials::Source,
    mut on_prompt: F,
) -> io::Result<Target>
where
    F: FnMut(crate::system::ssh::Prompt) -> bool,
{
    use futures_util::future::{Either, select};
    let (process, ssh) =
        crate::system::ssh::SshSession::sftp_command(&endpoint, &route, credential)?;
    let mut client = Client::spawn(process)?;
    let initialized = {
        let hello = Box::pin(client.initialize(Duration::from_secs(125)));
        let prompts = Box::pin(async move {
            loop {
                if let Some(prompt) = ssh.next_prompt()
                    && !on_prompt(prompt)
                {
                    return Err(failure("SFTP 认证已取消"));
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        });
        match select(hello, prompts).await {
            Either::Left((result, _)) | Either::Right((result, _)) => result,
        }
    };
    initialized?;
    Ok(Target {
        socket: PathBuf::new(),
        endpoint,
        shared: Some(std::sync::Arc::new(tokio::sync::Mutex::new(client))),
        route,
    })
}

#[derive(Debug, Clone)]
pub(crate) struct Entry {
    pub name: String,
    pub path: String,
    pub kind: Kind,
    pub bytes: Option<u64>,
    pub modified: Option<SystemTime>,
}

#[derive(Debug, Clone)]
pub(crate) struct Directory {
    pub path: String,
    pub entries: Vec<Entry>,
    pub limited: bool,
    pub skipped: usize,
}

pub(crate) fn child(parent: &str, name: &str) -> Option<String> {
    valid_name(name).then(|| format!("{}/{name}", parent.trim_end_matches('/')))
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name != "."
        && name != ".."
        && !name.contains('/')
        && !name.chars().any(char::is_control)
}

fn validate_path(path: &str) -> io::Result<()> {
    if !path.is_empty() && path.len() <= 4096 && !path.chars().any(char::is_control) {
        Ok(())
    } else {
        Err(failure("远程路径无效或过长"))
    }
}

pub(crate) async fn list(target: Target, path: String) -> io::Result<Directory> {
    validate_path(&path)?;
    timeout(Duration::from_secs(25), async {
        let mut client = target.open().await?;
        client.list(&path).await
    })
    .await
    .map_err(|_| failure("读取远程目录超时"))?
}

// Resolve links only for completion. Transfer operations need the original link type.
pub(crate) async fn completion_entries(target: Target, path: String) -> io::Result<Vec<Entry>> {
    validate_path(&path)?;
    let mut client = target.open().await?;
    let mut listing = client.list(&path).await?;
    // Keep the directory results even when resolving remote links is slow.
    let _ = timeout(Duration::from_secs(1), async {
        for entry in listing
            .entries
            .iter_mut()
            .take(4096)
            .filter(|entry| entry.kind == Kind::Link)
        {
            let child = format!("{}/{}", listing.path.trim_end_matches('/'), entry.name);
            if let Ok(attrs) = client.attrs(17, path_arg(&child)).await {
                entry.kind = attrs.kind;
            }
        }
    })
    .await;
    Ok(listing.entries)
}

pub(crate) async fn check(target: Target) -> io::Result<()> {
    timeout(Duration::from_secs(10), async {
        target
            .open()
            .await?
            .attrs(17, path_arg("."))
            .await
            .map(|_| ())
    })
    .await
    .map_err(|_| failure("SFTP 测试超时"))??;
    Ok(())
}

fn editable_child(parent: &str, name: &str) -> io::Result<String> {
    if !parent.starts_with('/') || name.contains(['\\', ':']) {
        return Err(failure("请输入同一目录内的文件名"));
    }
    let path = child(parent, name).ok_or_else(|| failure("请输入同一目录内的文件名"))?;
    validate_path(&path)?;
    Ok(path)
}

pub(crate) async fn rename(target: Target, parent: &str, old: &str, new: &str) -> io::Result<()> {
    let source = editable_child(parent, old)?;
    let destination = editable_child(parent, new)?;
    if source == destination {
        return Ok(());
    }
    timeout(Duration::from_secs(25), async {
        let mut client = target.open().await?;
        client.rename_entry(&source, &destination).await
    })
    .await
    .map_err(|_| failure("远程重命名超时"))?
}

pub(crate) async fn delete(target: Target, parent: &str, name: &str, kind: Kind) -> io::Result<()> {
    let path = editable_child(parent, name)?;
    timeout(Duration::from_secs(25), async {
        let mut client = target.open().await?;
        client.delete_entry(&path, kind).await
    })
    .await
    .map_err(|_| failure("远程删除超时"))?
}

pub(crate) async fn upload(target: Target, source: PathBuf, dest: String) -> io::Result<u64> {
    validate_path(&dest)?;
    let md = fs::symlink_metadata(&source).await?;
    if !md.is_file() || md.len() > MAX_BYTES {
        return Err(failure("只支持不超过 1 GiB 的普通文件"));
    }
    let input = File::open(source).await?;
    upload_opened(target, input, dest).await
}

/// Same no-clobber upload protocol for an already validated/open local file.
pub(crate) async fn upload_opened(
    target: Target,
    mut input: File,
    dest: String,
) -> io::Result<u64> {
    validate_path(&dest)?;
    let metadata = input.metadata().await?;
    if !metadata.is_file() || metadata.len() > MAX_BYTES {
        return Err(failure("只支持不超过 1 GiB 的普通文件"));
    }
    let mut client = target.clone().open().await?;
    let temporary = format!(
        "{}/.oshell-{}.partial",
        dest.rsplit_once('/').map_or(".", |(dir, _)| dir),
        Uuid::new_v4()
    );
    let mut attempted_open = false;
    let mut created = false;
    let result = timeout(TRANSFER_TIMEOUT, async {
        client.assert_absent(&dest).await?;
        attempted_open = true;
        let handle = client.open(&temporary, 2 | 8 | 32, 0o600).await?;
        created = true;
        let result = async {
            let mut offset = 0u64;
            let mut chunk = vec![0; CHUNK];
            loop {
                let size = input.read(&mut chunk).await?;
                if size == 0 {
                    break;
                };
                if offset + size as u64 > MAX_BYTES {
                    return Err(failure("文件超过 1 GiB"));
                }
                let mut args = Vec::new();
                encode_string(&mut args, &handle);
                args.extend_from_slice(&offset.to_be_bytes());
                encode_string(&mut args, &chunk[..size]);
                client.request(6, args).await?.check_status()?;
                offset += size as u64;
            }
            Ok(offset)
        }
        .await;
        let closed = client.close(&handle).await;
        let bytes = result?;
        closed?;
        // SFTP v3 standard RENAME is non-overwriting. Do not use posix-rename.
        client.assert_absent(&dest).await?;
        let mut args = path_arg(&temporary);
        encode_string(&mut args, dest.as_bytes());
        client.request(18, args).await?.check_status()?;
        Ok(bytes)
    })
    .await
    .unwrap_or_else(|_| Err(failure("上传超时")));
    if attempted_open
        && !created
        && let Err(error) = &result
    {
        return Err(failure(format!(
            "{error}；若仍有临时文件，请检查 {temporary}"
        )));
    }
    if created && let Err(error) = result {
        // A timed-out channel may be desynchronized; use another multiplex channel.
        drop(client);
        if target.independent() {
            return Err(failure(format!(
                "{error}；若仍有临时文件，请检查 {temporary}"
            )));
        }
        let cleanup = timeout(REQUEST_TIMEOUT, async {
            let mut cleanup = target.open().await?;
            let answer = cleanup.request(13, path_arg(&temporary)).await?;
            match answer.status()? {
                0 | 2 => Ok(()),
                _ => Err(failure("无法清理远程临时文件")),
            }
        })
        .await;
        if !matches!(cleanup, Ok(Ok(()))) {
            return Err(failure(format!(
                "{error}；若仍有临时文件，请检查 {temporary}"
            )));
        }
        return Err(error);
    }
    result
}

pub(crate) async fn download(target: Target, source: String, dest: PathBuf) -> io::Result<u64> {
    validate_path(&source)?;
    let parent = dest.parent().ok_or_else(|| failure("本机目标目录无效"))?;
    match fs::symlink_metadata(&dest).await {
        Ok(_) => return Err(exists()),
        Err(err) if err.kind() == io::ErrorKind::NotFound => {}
        Err(err) => return Err(err),
    }
    // tempfile atomically reserves a local name, and drops it on any error.
    let temporary = tempfile::Builder::new()
        .prefix(".oshell-")
        .suffix(".partial")
        .tempfile_in(parent)?;
    let mut output = File::from_std(temporary.as_file().try_clone()?);
    let bytes = timeout(TRANSFER_TIMEOUT, async {
        let mut client = target.open().await?;
        let remote = client.attrs(7, path_arg(&source)).await?;
        if remote.kind != Kind::File || remote.size.is_some_and(|s| s > MAX_BYTES) {
            return Err(failure("只支持不超过 1 GiB 的普通文件"));
        }
        let handle = client.open(&source, 1, 0).await?;
        let mut args = Vec::new();
        encode_string(&mut args, &handle);
        let opened = client.attrs(8, args).await?;
        if opened.kind != Kind::File || opened.size.is_some_and(|s| s > MAX_BYTES) {
            return Err(failure("远程文件已变化或超过 1 GiB"));
        }
        let mut offset = 0u64;
        loop {
            let mut args = Vec::new();
            encode_string(&mut args, &handle);
            args.extend_from_slice(&offset.to_be_bytes());
            args.extend_from_slice(&(CHUNK as u32).to_be_bytes());
            let answer = client.request(5, args).await?;
            if answer.kind == STATUS && answer.status()? == 1 {
                break;
            }
            let chunk = answer.expect(DATA)?.string()?;
            if chunk.is_empty() || chunk.len() > CHUNK || offset + chunk.len() as u64 > MAX_BYTES {
                return Err(failure("远程文件内容无效或超过 1 GiB"));
            }
            output.write_all(chunk).await?;
            offset += chunk.len() as u64;
        }
        client.close(&handle).await?;
        output.sync_all().await?;
        Ok::<_, io::Error>(offset)
    })
    .await
    .map_err(|_| failure("下载超时"))??;
    drop(output);
    temporary.persist_noclobber(dest).map_err(|e| {
        if e.error.kind() == io::ErrorKind::AlreadyExists {
            exists()
        } else {
            e.error
        }
    })?;
    Ok(bytes)
}

#[derive(Debug, Default)]
pub(crate) struct TransferReport {
    pub bytes: u64,
    pub files: usize,
    pub skipped: usize,
}

async fn remote_kind(target: &Target, path: &str) -> io::Result<Option<Kind>> {
    timeout(REQUEST_TIMEOUT, async {
        let mut client = target.clone().open().await?;
        match client.attrs(7, path_arg(path)).await {
            Ok(attrs) => Ok(Some(attrs.kind)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    })
    .await
    .map_err(|_| failure("读取远程条目超时"))?
}

async fn ensure_directory(target: &Target, path: &str) -> io::Result<()> {
    validate_path(path)?;
    if let Some(kind) = remote_kind(target, path).await? {
        return match kind {
            Kind::Folder => Ok(()),
            _ => Err(failure("远程同名条目不是目录")),
        };
    }
    timeout(REQUEST_TIMEOUT, async {
        let mut client = target.clone().open().await?;
        client.request(14, path_arg(path)).await?.check_status()
    })
    .await
    .map_err(|_| failure("创建远程目录超时"))?
}

/// Upload one file or a directory tree. Existing remote files are skipped.
pub(crate) async fn upload_tree(
    target: Target,
    source: PathBuf,
    dest_dir: String,
    kind: Kind,
) -> io::Result<TransferReport> {
    validate_path(&dest_dir)?;
    let name = source
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| failure("不支持此文件名"))?;
    let root = child(&dest_dir, name).ok_or_else(|| failure("不支持此文件名"))?;
    if kind != Kind::Folder {
        let existing = remote_kind(&target, &root).await?;
        if existing.is_some() {
            return Ok(TransferReport {
                skipped: 1,
                ..TransferReport::default()
            });
        }
        let bytes = upload(target, source, root).await?;
        return Ok(TransferReport {
            bytes,
            files: 1,
            skipped: 0,
        });
    }
    ensure_directory(&target, &root).await?;
    let mut report = TransferReport::default();
    let mut stack = vec![(source, root, 0usize)];
    while let Some((local, remote, depth)) = stack.pop() {
        if depth > 32 {
            return Err(failure("目录层级超过 32 层"));
        }
        let mut entries = fs::read_dir(&local).await?;
        while let Some(entry) = entries.next_entry().await? {
            let name = entry
                .file_name()
                .into_string()
                .map_err(|_| failure("本机文件名不是有效文本"))?;
            let destination = child(&remote, &name).ok_or_else(|| failure("不支持此文件名"))?;
            let metadata = fs::symlink_metadata(entry.path()).await?;
            if override_count(&mut report)? {
                return Err(failure("单次传输条目超过 10000 个"));
            }
            if metadata.is_dir() {
                ensure_directory(&target, &destination).await?;
                stack.push((entry.path(), destination, depth + 1));
            } else if metadata.is_file() {
                if remote_kind(&target, &destination).await?.is_some() {
                    report.skipped += 1;
                    continue;
                }
                let bytes = upload(target.clone(), entry.path(), destination).await?;
                report.bytes += bytes;
                report.files += 1;
            } else {
                report.skipped += 1;
            }
        }
    }
    Ok(report)
}

/// Download one file or a directory tree. Existing local files are skipped.
pub(crate) async fn download_tree(
    target: Target,
    source: String,
    dest: PathBuf,
    kind: Kind,
) -> io::Result<TransferReport> {
    validate_path(&source)?;
    if kind != Kind::Folder {
        match fs::symlink_metadata(&dest).await {
            Ok(_) => {
                return Ok(TransferReport {
                    skipped: 1,
                    ..TransferReport::default()
                });
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        let bytes = download(target, source, dest).await?;
        return Ok(TransferReport {
            bytes,
            files: 1,
            skipped: 0,
        });
    }
    match fs::symlink_metadata(&dest).await {
        Ok(metadata) if !metadata.is_dir() => return Err(failure("本机同名条目不是目录")),
        Ok(_) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => fs::create_dir_all(&dest).await?,
        Err(error) => return Err(error),
    }
    let mut report = TransferReport::default();
    let mut stack = vec![(source, dest, 0usize)];
    while let Some((remote, local, depth)) = stack.pop() {
        if depth > 32 {
            return Err(failure("目录层级超过 32 层"));
        }
        let directory = list(target.clone(), remote).await?;
        for entry in directory.entries {
            let destination = local.join(&entry.name);
            if !valid_local_name(&entry.name) {
                report.skipped += 1;
                continue;
            }
            if override_count(&mut report)? {
                return Err(failure("单次传输条目超过 10000 个"));
            }
            match entry.kind {
                Kind::Folder => {
                    match fs::symlink_metadata(&destination).await {
                        Ok(metadata) if !metadata.is_dir() => {
                            report.skipped += 1;
                            continue;
                        }
                        Ok(_) => {}
                        Err(error) if error.kind() == io::ErrorKind::NotFound => {
                            fs::create_dir_all(&destination).await?
                        }
                        Err(error) => return Err(error),
                    }
                    stack.push((entry.path, destination, depth + 1));
                }
                Kind::File => {
                    if fs::symlink_metadata(&destination).await.is_ok() {
                        report.skipped += 1;
                        continue;
                    }
                    let bytes = download(target.clone(), entry.path, destination).await?;
                    report.bytes += bytes;
                    report.files += 1;
                }
                Kind::Link | Kind::Other => report.skipped += 1,
            }
        }
    }
    Ok(report)
}

fn override_count(report: &mut TransferReport) -> io::Result<bool> {
    Ok(report.files + report.skipped >= 10_000)
}

fn valid_local_name(name: &str) -> bool {
    let mut components = std::path::Path::new(name).components();
    matches!(components.next(), Some(std::path::Component::Normal(_)))
        && components.next().is_none()
        && !(cfg!(windows) && (name.contains(['\\', ':']) || name.ends_with(['.', ' '])))
}

struct Client {
    _child: Child,
    input: ChildStdin,
    output: ChildStdout,
    request_id: u32,
    request_in_flight: bool,
}

impl Client {
    async fn connect(target: Target) -> io::Result<Self> {
        if !target.socket.exists() {
            return Err(failure("SSH 共享通道已关闭"));
        }
        let endpoint = target.endpoint;
        let mut process = Command::new("ssh");
        process
            .args([
                "-F",
                "none",
                "-o",
                "ControlMaster=no",
                "-o",
                "BatchMode=yes",
                "-o",
                "ProxyCommand=false",
                "-T",
                "-S",
            ])
            .arg(target.socket)
            .args(["-p", &endpoint.port.to_string()]);
        if !endpoint.user.is_empty() {
            process.args(["-l", &endpoint.user]);
        }
        process.args(["-s", "--", &endpoint.address, "sftp"]);
        Self::start(process).await
    }

    async fn start(process: Command) -> io::Result<Self> {
        let mut client = Self::spawn(process)?;
        client.initialize(REQUEST_TIMEOUT).await?;
        Ok(client)
    }

    fn spawn(mut process: Command) -> io::Result<Self> {
        let mut child = process
            .kill_on_drop(true)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        Ok(Self {
            input: child.stdin.take().ok_or_else(invalid)?,
            output: child.stdout.take().ok_or_else(invalid)?,
            _child: child,
            request_id: 0,
            request_in_flight: false,
        })
    }

    async fn initialize(&mut self, wait: Duration) -> io::Result<()> {
        self.send(&[1, 0, 0, 0, 3]).await?;
        let hello = self.receive_with_timeout(wait).await?;
        let mut reply = Cursor(&hello);
        if reply.byte()? != 2 || reply.u32()? != 3 {
            return Err(failure("远程主机未提供 SFTP v3 子系统"));
        }
        Ok(())
    }

    async fn send(&mut self, packet: &[u8]) -> io::Result<()> {
        timeout(REQUEST_TIMEOUT, async {
            self.input.write_u32(packet.len() as u32).await?;
            self.input.write_all(packet).await?;
            self.input.flush().await
        })
        .await
        .map_err(|_| failure("SFTP 写入超时"))?
    }

    async fn receive_with_timeout(&mut self, wait: Duration) -> io::Result<Vec<u8>> {
        timeout(wait, async {
            let length =
                self.output
                    .read_u32()
                    .await
                    .map_err(|_| failure("SFTP 子系统已关闭或不可用"))? as usize;
            if length == 0 || length > MAX_PACKET {
                return Err(invalid());
            }
            let mut body = vec![0; length];
            self.output.read_exact(&mut body).await?;
            Ok(body)
        })
        .await
        .map_err(|_| failure("SFTP 读取超时"))?
    }

    async fn request(&mut self, kind: u8, args: Vec<u8>) -> io::Result<Reply> {
        if self.request_in_flight {
            return Err(failure("SFTP 通道已失步，请重新连接"));
        }
        self.request_in_flight = true;
        self.request_id = self.request_id.wrapping_add(1);
        let mut packet = Vec::with_capacity(5 + args.len());
        packet.push(kind);
        packet.extend_from_slice(&self.request_id.to_be_bytes());
        packet.extend(args);
        self.send(&packet).await?;
        let body = self.receive_with_timeout(REQUEST_TIMEOUT).await?;
        let mut cursor = Cursor(&body);
        let kind = cursor.byte()?;
        if cursor.u32()? != self.request_id {
            return Err(invalid());
        }
        self.request_in_flight = false;
        Ok(Reply { kind, body })
    }

    async fn attrs(&mut self, code: u8, args: Vec<u8>) -> io::Result<Attributes> {
        let reply = self.request(code, args).await?;
        read_attrs(&mut reply.expect(ATTRS)?)
    }

    async fn assert_absent(&mut self, path: &str) -> io::Result<()> {
        let reply = self.request(7, path_arg(path)).await?;
        match reply.kind {
            ATTRS => Err(exists()),
            STATUS if reply.status()? == 2 => Ok(()),
            _ => Err(reply.error()),
        }
    }

    async fn rename_entry(&mut self, source: &str, destination: &str) -> io::Result<()> {
        self.assert_absent(destination).await?;
        let mut args = path_arg(source);
        encode_string(&mut args, destination.as_bytes());
        // The standard SFTP v3 operation fails if the target exists. Do
        // not use the posix-rename extension, which can replace it.
        self.request(18, args).await?.check_status()
    }

    async fn delete_entry(&mut self, path: &str, expected: Kind) -> io::Result<()> {
        let found = self.attrs(7, path_arg(path)).await?.kind; // LSTAT; never follow link.
        let opcode = match (found, expected) {
            (Kind::Folder, Kind::Folder) => 15, // RMDIR: empty directory only.
            (Kind::File, Kind::File) | (Kind::Link, Kind::Link) => 13, // REMOVE: no recursion.
            _ => return Err(failure("所选条目类型已改变或不支持删除，请刷新目录。")),
        };
        self.request(opcode, path_arg(path)).await?.check_status()
    }

    async fn open(&mut self, path: &str, flags: u32, permissions: u32) -> io::Result<Vec<u8>> {
        let mut args = path_arg(path);
        args.extend_from_slice(&flags.to_be_bytes());
        args.extend_from_slice(&(if permissions == 0 { 0u32 } else { 4 }).to_be_bytes());
        if permissions != 0 {
            args.extend_from_slice(&permissions.to_be_bytes());
        }
        let reply = self.request(3, args).await?;
        Ok(reply.expect(HANDLE)?.string()?.to_vec())
    }

    async fn close(&mut self, handle: &[u8]) -> io::Result<()> {
        let mut args = Vec::new();
        encode_string(&mut args, handle);
        self.request(4, args).await?.check_status()
    }

    async fn list(&mut self, requested: &str) -> io::Result<Directory> {
        let reply = self.request(16, path_arg(requested)).await?;
        let mut real = reply.expect(NAME)?;
        if real.u32()? != 1 {
            return Err(invalid());
        }
        let path = std::str::from_utf8(real.string()?)
            .map_err(|_| invalid())?
            .to_owned();
        validate_path(&path)?;
        if !path.starts_with('/') {
            return Err(invalid());
        }
        let opened = self.request(11, path_arg(&path)).await?;
        let handle = opened.expect(HANDLE)?.string()?.to_vec();
        let mut directory = Directory {
            path,
            entries: Vec::new(),
            limited: false,
            skipped: 0,
        };
        let mut seen = 0;
        while seen < ENTRY_LIMIT {
            let mut arg = Vec::new();
            encode_string(&mut arg, &handle);
            let reply = self.request(12, arg).await?;
            if reply.kind == STATUS && reply.status()? == 1 {
                break;
            }
            let mut rows = reply.expect(NAME)?;
            let count = rows.u32()? as usize;
            if count == 0 || count > ENTRY_LIMIT {
                return Err(invalid());
            }
            for _ in 0..count {
                if seen == ENTRY_LIMIT {
                    directory.limited = true;
                    break;
                }
                seen += 1;
                let bytes = rows.string()?;
                let _ = rows.string()?; // display metadata comes from typed attrs, not the longname.
                let attrs = read_attrs(&mut rows)?;
                if bytes == b"." || bytes == b".." {
                    continue;
                }
                let Some(name) = std::str::from_utf8(bytes)
                    .ok()
                    .filter(|name| valid_name(name))
                else {
                    directory.skipped += 1;
                    continue;
                };
                directory.entries.push(Entry {
                    name: name.to_owned(),
                    path: child(&directory.path, name).ok_or_else(invalid)?,
                    kind: attrs.kind,
                    bytes: if attrs.kind == Kind::File {
                        attrs.size
                    } else {
                        None
                    },
                    modified: attrs.modified,
                });
            }
        }
        directory.limited |= seen == ENTRY_LIMIT;
        self.close(&handle).await?;
        directory
            .entries
            .sort_by_cached_key(|entry| (entry.kind != Kind::Folder, entry.name.to_lowercase()));
        Ok(directory)
    }
}

struct Reply {
    kind: u8,
    body: Vec<u8>,
}

impl Reply {
    fn expect(&self, kind: u8) -> io::Result<Cursor<'_>> {
        if self.kind != kind {
            return Err(self.error());
        }
        Ok(Cursor(&self.body[5..]))
    }

    fn status(&self) -> io::Result<u32> {
        if self.kind != STATUS {
            return Err(invalid());
        }
        Cursor(&self.body[5..]).u32()
    }

    fn check_status(&self) -> io::Result<()> {
        if self.status()? == 0 {
            Ok(())
        } else {
            Err(self.error())
        }
    }

    fn error(&self) -> io::Error {
        match self.status() {
            Ok(2) => io::Error::new(io::ErrorKind::NotFound, "远程文件或目录不存在"),
            Ok(3) => io::Error::new(io::ErrorKind::PermissionDenied, "远程权限不足"),
            Ok(EXISTS) => exists(),
            Ok(8) => failure("服务器不支持此 SFTP 操作"),
            Ok(code) => failure(format!("SFTP 请求失败（状态 {code}）")),
            Err(_) => invalid(),
        }
    }
}

struct Attributes {
    size: Option<u64>,
    kind: Kind,
    modified: Option<SystemTime>,
}
fn read_attrs(cursor: &mut Cursor<'_>) -> io::Result<Attributes> {
    let flags = cursor.u32()?;
    if flags & !0x8000_000f != 0 {
        return Err(invalid());
    }
    let size = if flags & 1 != 0 {
        Some(cursor.u64()?)
    } else {
        None
    };
    if flags & 2 != 0 {
        cursor.take(8)?;
    }
    let kind = if flags & 4 != 0 {
        match cursor.u32()? & 0o170000 {
            0o040000 => Kind::Folder,
            0o100000 => Kind::File,
            0o120000 => Kind::Link,
            _ => Kind::Other,
        }
    } else {
        Kind::Other
    };
    let modified = if flags & 8 != 0 {
        cursor.u32()?;
        Some(UNIX_EPOCH + Duration::from_secs(cursor.u32()? as u64))
    } else {
        None
    };
    if flags & 0x8000_0000 != 0 {
        let count = cursor.u32()?;
        if count > 64 {
            return Err(invalid());
        }
        for _ in 0..count {
            cursor.string()?;
            cursor.string()?;
        }
    }
    Ok(Attributes {
        size,
        kind,
        modified,
    })
}

struct Cursor<'a>(&'a [u8]);
impl<'a> Cursor<'a> {
    fn take(&mut self, n: usize) -> io::Result<&'a [u8]> {
        if n > self.0.len() {
            return Err(invalid());
        }
        let (head, rest) = self.0.split_at(n);
        self.0 = rest;
        Ok(head)
    }
    fn byte(&mut self) -> io::Result<u8> {
        Ok(self.take(1)?[0])
    }
    fn u32(&mut self) -> io::Result<u32> {
        Ok(u32::from_be_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn u64(&mut self) -> io::Result<u64> {
        Ok(u64::from_be_bytes(self.take(8)?.try_into().unwrap()))
    }
    fn string(&mut self) -> io::Result<&'a [u8]> {
        let n = self.u32()? as usize;
        self.take(n)
    }
}

fn encode_string(dst: &mut Vec<u8>, content: &[u8]) {
    dst.extend_from_slice(&(content.len() as u32).to_be_bytes());
    dst.extend_from_slice(content);
}
fn path_arg(path: &str) -> Vec<u8> {
    let mut args = Vec::new();
    encode_string(&mut args, path.as_bytes());
    args
}
fn failure(message: impl Into<String>) -> io::Error {
    io::Error::other(message.into())
}
fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "无效的 SFTP 响应")
}
fn exists() -> io::Error {
    io::Error::new(io::ErrorKind::AlreadyExists, "目标已经存在，未覆盖文件")
}

#[cfg(test)]
mod tests {
    #[test]
    #[ignore = "requires installed OpenSSH sftp-server"]
    fn independent_transport_keeps_one_subsystem_for_repeated_operations() {
        use crate::system::ssh::Auth;
        let dir = tempfile::tempdir().unwrap();
        let parent = dir.path().to_string_lossy().to_string();
        std::fs::write(dir.path().join("before.txt"), b"fixture").unwrap();
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async {
                let mut process = Command::new("/usr/lib/openssh/sftp-server");
                process.current_dir(dir.path());
                let client = Client::start(process).await.unwrap();
                let target = Target {
                    socket: PathBuf::new(),
                    endpoint: Endpoint {
                        address: "fixture.invalid".into(),
                        port: 22,
                        user: "fixture".into(),
                        auth: Auth::Default,
                        key_path: String::new(),
                    },
                    shared: Some(std::sync::Arc::new(tokio::sync::Mutex::new(client))),
                    route: Default::default(),
                };
                assert!(
                    list(target.clone(), parent.clone())
                        .await
                        .unwrap()
                        .entries
                        .iter()
                        .any(|e| e.name == "before.txt")
                );
                rename(target.clone(), &parent, "before.txt", "after.txt")
                    .await
                    .unwrap();
                assert!(
                    list(target.clone(), parent.clone())
                        .await
                        .unwrap()
                        .entries
                        .iter()
                        .any(|e| e.name == "after.txt")
                );
                delete(target.clone(), &parent, "after.txt", Kind::File)
                    .await
                    .unwrap();
                assert!(list(target, parent).await.unwrap().entries.is_empty());
            });
    }

    use super::*;

    fn runtime() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
    }

    #[test]
    fn packet_parser_rejects_truncation_and_bad_paths() {
        assert!(Cursor(&[0, 0, 0, 5, 1]).string().is_err());
        assert!(child("/tmp", "../escape").is_none());
        assert!(child("/tmp", "x\nls").is_none());
        assert_eq!(child("/", "文 件.txt").as_deref(), Some("/文 件.txt"));
        assert!(editable_child("/tmp", "sub/entry").is_err());
        assert!(editable_child("/tmp", "sub\\entry").is_err());
        assert!(editable_child("/tmp", "").is_err());
    }

    #[test]
    #[ignore = "requires packaged Linux OpenSSH sftp-server"]
    fn talks_to_system_sftp_subsystem_without_a_shell() {
        let directory = tempfile::tempdir().unwrap();
        std::fs::write(directory.path().join("文 件.txt"), b"hello").unwrap();
        std::fs::create_dir(directory.path().join("dir")).unwrap();
        runtime().block_on(async {
            let mut command = Command::new("/usr/lib/openssh/sftp-server");
            command.current_dir(directory.path());
            let mut client = Client::start(command).await.unwrap();
            let listing = client.list(".").await.unwrap();
            assert_eq!(listing.entries.len(), 2);
            assert_eq!(listing.entries[0].kind, Kind::Folder);
            assert_eq!(listing.entries[1].name, "文 件.txt");
            assert_eq!(listing.entries[1].bytes, Some(5));
            let path = listing.entries[1].path.clone();
            assert_eq!(
                client.assert_absent(&path).await.unwrap_err().kind(),
                io::ErrorKind::AlreadyExists
            );
            let handle = client.open(&path, 1, 0).await.unwrap();
            let mut args = Vec::new();
            encode_string(&mut args, &handle);
            args.extend_from_slice(&0u64.to_be_bytes());
            args.extend_from_slice(&5u32.to_be_bytes());
            let reply = client.request(5, args).await.unwrap();
            assert_eq!(reply.expect(DATA).unwrap().string().unwrap(), b"hello");
            client.close(&handle).await.unwrap();
        });
    }

    #[cfg(unix)]
    #[test]
    #[ignore = "requires packaged Linux OpenSSH sftp-server"]
    fn remote_edit_refuses_overwrite_and_deletes_only_selected_entry() {
        let fixture = tempfile::tempdir().unwrap();
        let root = fixture.path();
        std::fs::write(root.join("source"), b"source").unwrap();
        std::fs::write(root.join("occupied"), b"occupied").unwrap();
        std::fs::create_dir(root.join("nonempty")).unwrap();
        std::fs::write(root.join("nonempty/keep"), b"keep").unwrap();
        std::fs::create_dir(root.join("empty")).unwrap();
        std::os::unix::fs::symlink(root.join("nonempty"), root.join("link")).unwrap();
        assert!(editable_child("/tmp", "../other").is_err());
        assert!(editable_child("/tmp", "sub\\other").is_err());
        assert!(editable_child(".", "name").is_err());
        runtime().block_on(async {
            let mut command = Command::new("/usr/lib/openssh/sftp-server");
            command.current_dir(root);
            let mut client = Client::start(command).await.unwrap();
            let dir = client.list(".").await.unwrap().path;
            let path = |name| editable_child(&dir, name).unwrap();
            let source = path("source");
            let occupied = path("occupied");
            let destination = path("改 名");
            assert_eq!(
                client
                    .rename_entry(&source, &occupied)
                    .await
                    .unwrap_err()
                    .kind(),
                io::ErrorKind::AlreadyExists
            );
            assert_eq!(std::fs::read(root.join("source")).unwrap(), b"source");
            assert_eq!(std::fs::read(root.join("occupied")).unwrap(), b"occupied");
            client.rename_entry(&source, &destination).await.unwrap();
            assert!(!root.join("source").exists());
            assert_eq!(std::fs::read(root.join("改 名")).unwrap(), b"source");
            assert!(
                client
                    .delete_entry(&path("nonempty"), Kind::Folder)
                    .await
                    .is_err()
            );
            assert!(
                client
                    .delete_entry(&path("link"), Kind::Folder)
                    .await
                    .is_err()
            );
            client
                .delete_entry(&path("link"), Kind::Link)
                .await
                .unwrap();
            assert!(std::fs::symlink_metadata(root.join("link")).is_err());
            assert_eq!(std::fs::read(root.join("nonempty/keep")).unwrap(), b"keep");
            client
                .delete_entry(&path("empty"), Kind::Folder)
                .await
                .unwrap();
            client.delete_entry(&destination, Kind::File).await.unwrap();
            assert!(!root.join("empty").exists());
            assert!(!root.join("改 名").exists());
        });
    }

    #[test]
    #[ignore = "requires packaged Linux OpenSSH sftp-server"]
    fn opened_file_upload_never_replaces_destination() {
        let fixture = tempfile::tempdir().unwrap();
        let source = fixture.path().join("source.bin");
        let occupied = fixture.path().join("occupied.bin");
        let new = fixture.path().join("new.bin");
        std::fs::write(&source, b"upload fixture").unwrap();
        std::fs::write(&occupied, b"existing").unwrap();
        runtime().block_on(async {
            let mut process = Command::new("/usr/lib/openssh/sftp-server");
            process.current_dir(fixture.path());
            let client = Client::start(process).await.unwrap();
            let target = Target {
                socket: PathBuf::new(),
                endpoint: Endpoint {
                    address: "fixture.invalid".into(),
                    port: 22,
                    user: "fixture".into(),
                    auth: crate::system::ssh::Auth::Default,
                    key_path: String::new(),
                },
                shared: Some(std::sync::Arc::new(tokio::sync::Mutex::new(client))),
                route: Default::default(),
            };
            assert_eq!(
                upload_opened(
                    target.clone(),
                    File::open(&source).await.unwrap(),
                    occupied.to_string_lossy().into_owned()
                )
                .await
                .unwrap_err()
                .kind(),
                io::ErrorKind::AlreadyExists
            );
            assert_eq!(std::fs::read(&occupied).unwrap(), b"existing");
            let bytes = upload_opened(
                target,
                File::open(&source).await.unwrap(),
                new.to_string_lossy().into_owned(),
            )
            .await
            .unwrap();
            assert_eq!(bytes, 14);
            assert_eq!(std::fs::read(new).unwrap(), b"upload fixture");
        });
    }

    #[test]
    #[ignore = "requires authenticated loopback fixture ControlMaster"]
    fn loopback_sftp_roundtrip_and_refuses_overwrite() {
        let socket = std::env::var_os("OSHELL_TEST_SSH_SOCKET")
            .expect("fixture socket")
            .into();
        let port = std::env::var("OSHELL_TEST_SSH_PORT")
            .unwrap()
            .parse()
            .unwrap();
        let user = std::env::var("OSHELL_TEST_SSH_USER").unwrap_or_else(|_| "oshell-test".into());
        let target = Target {
            shared: None,
            route: Default::default(),
            socket,
            endpoint: Endpoint {
                address: "127.0.0.1".into(),
                port,
                user,
                auth: crate::system::ssh::Auth::Agent,
                key_path: String::new(),
            },
        };
        let fixture = tempfile::tempdir().unwrap();
        let source = fixture.path().join("源.txt");
        let dest = fixture.path().join("下载.txt");
        let data: Vec<u8> = (0..93_000).map(|i| (i % 255) as u8).collect();
        std::fs::write(&source, &data).unwrap();
        runtime().block_on(async {
            let dir = list(
                target.clone(),
                std::env::var("OSHELL_TEST_SFTP_DIR").unwrap_or_else(|_| ".".into()),
            )
            .await
            .unwrap();
            let remote = child(&dir.path, &format!("残影 {}.txt", Uuid::new_v4())).unwrap();
            assert_eq!(
                upload(target.clone(), source.clone(), remote.clone())
                    .await
                    .unwrap(),
                data.len() as u64
            );
            assert_eq!(
                upload(target.clone(), source, remote.clone())
                    .await
                    .unwrap_err()
                    .kind(),
                io::ErrorKind::AlreadyExists
            );
            assert_eq!(
                download(target.clone(), remote.clone(), dest.clone())
                    .await
                    .unwrap(),
                data.len() as u64
            );
            assert_eq!(std::fs::read(&dest).unwrap(), data);
            assert_eq!(
                download(target.clone(), remote.clone(), dest)
                    .await
                    .unwrap_err()
                    .kind(),
                io::ErrorKind::AlreadyExists
            );
            let mut client = Client::connect(target).await.unwrap();
            client
                .request(13, path_arg(&remote))
                .await
                .unwrap()
                .check_status()
                .unwrap();
        });
    }
}
