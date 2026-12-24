use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::post,
};
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    collections::{BTreeSet, VecDeque},
    io,
    net::{Ipv4Addr, TcpListener},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use subtle::ConstantTimeEq;
use tokio::sync::oneshot;
use uuid::Uuid;

const VERSION: &str = "2025-11-25";
const VERSIONS: &[&str] = &[VERSION, "2025-06-18", "2025-03-26"];
const MAX_JOBS: usize = 32;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Permission {
    Hosts,
    Commands,
    Connect,
    Diagnostics,
    AutoConnect,
    Execute,
    Upload,
}

#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Permissions {
    hosts: bool,
    commands: bool,
    connect: bool,
    diagnostics: bool,
    auto_connect: bool,
    execute: bool,
    upload: bool,
}

impl Permissions {
    pub(super) fn allows(&self, permission: Permission) -> bool {
        match permission {
            Permission::Hosts => self.hosts,
            Permission::Commands => self.commands,
            Permission::Connect => self.connect,
            Permission::Diagnostics => self.diagnostics,
            Permission::AutoConnect => self.auto_connect,
            Permission::Execute => self.execute,
            Permission::Upload => self.upload,
        }
    }

    pub(super) fn set(&mut self, permission: Permission, enabled: bool) {
        match permission {
            Permission::Hosts => self.hosts = enabled,
            Permission::Commands => self.commands = enabled,
            Permission::Connect => self.connect = enabled,
            Permission::Diagnostics => self.diagnostics = enabled,
            Permission::AutoConnect => self.auto_connect = enabled,
            Permission::Execute => self.execute = enabled,
            Permission::Upload => self.upload = enabled,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct Host {
    pub(crate) id: i64,
    pub(crate) name: String,
    #[serde(skip)]
    pub(crate) review: Option<String>,
    #[serde(skip)]
    pub(crate) connected: bool,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct Template {
    pub(crate) name: String,
    pub(crate) command: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Diagnostic {
    Disk,
    Uptime,
}

impl Diagnostic {
    pub(crate) fn command(self) -> &'static str {
        match self {
            Self::Disk => "df -h",
            Self::Uptime => "uptime",
        }
    }
}

#[derive(Debug, Clone)]
pub(super) enum Operation {
    Connect,
    AutoConnect,
    Diagnostic(Diagnostic),
    Execute(String),
    Upload {
        source: PathBuf,
        destination: String,
    },
}

impl Operation {
    fn permission(&self) -> Permission {
        match self {
            Self::Connect => Permission::Connect,
            Self::AutoConnect => Permission::AutoConnect,
            Self::Diagnostic(_) => Permission::Diagnostics,
            Self::Execute(_) => Permission::Execute,
            Self::Upload { .. } => Permission::Upload,
        }
    }

    fn automatic(&self) -> bool {
        matches!(
            self,
            Self::AutoConnect | Self::Execute(_) | Self::Upload { .. }
        )
    }

    pub(super) fn label(&self) -> &'static str {
        match self {
            Self::Connect | Self::AutoConnect => "连接",
            Self::Diagnostic(_) => "诊断",
            Self::Execute(_) => "远程命令",
            Self::Upload { .. } => "上传文件",
        }
    }
}

#[derive(Debug, Clone)]
pub(super) struct Job {
    pub(super) id: Uuid,
    pub(super) host: Host,
    pub(super) operation: Operation,
    created: Instant,
    result: JobResult,
}

#[derive(Debug, Clone)]
enum JobResult {
    Pending,
    Running,
    Done { status: &'static str, text: String },
}

#[derive(Default)]
pub(super) struct Snapshot {
    pub(super) hosts: Vec<Host>,
    pub(super) commands: Vec<Template>,
}

#[derive(Default)]
pub(super) struct Policy {
    pub(super) permissions: Permissions,
    pub(super) allowed: BTreeSet<i64>,
    pub(super) snapshot: Snapshot,
    jobs: VecDeque<Job>,
    pub(super) upload_dirs: BTreeSet<PathBuf>,
}

impl Policy {
    fn allowed(&self, host: i64, operation: &Operation) -> bool {
        self.permissions.allows(operation.permission())
            && self.allowed.contains(&host)
            && self
                .snapshot
                .hosts
                .iter()
                .any(|entry| entry.id == host && entry.review.is_some())
            && match operation {
                Operation::Upload { source, .. } => {
                    self.upload_dirs.iter().any(|dir| source.starts_with(dir))
                }
                _ => true,
            }
    }

    fn same_host(&self, host: &Host) -> bool {
        self.snapshot
            .hosts
            .iter()
            .any(|entry| entry.id == host.id && entry.review == host.review)
    }

    pub(super) fn prune(&mut self) {
        let now = Instant::now();
        for job in &mut self.jobs {
            if matches!(job.result, JobResult::Pending)
                && (!self.permissions.allows(job.operation.permission())
                    || !self.allowed.contains(&job.host.id)
                    || !self
                        .snapshot
                        .hosts
                        .iter()
                        .any(|host| host.id == job.host.id && host.review == job.host.review)
                    || matches!(&job.operation, Operation::Upload { source, .. } if !self.upload_dirs.iter().any(|dir| source.starts_with(dir))))
            {
                job.result = JobResult::Done {
                    status: "denied",
                    text: "权限已关闭或主机不再可用".into(),
                };
            }
            if matches!(job.result, JobResult::Pending)
                && now.duration_since(job.created) >= Duration::from_secs(120)
            {
                job.result = JobResult::Done {
                    status: "expired",
                    text: "确认请求已过期".into(),
                };
            }
        }
        self.jobs.retain(|job| {
            matches!(job.result, JobResult::Running)
                || now.duration_since(job.created) < Duration::from_secs(600)
        });
    }

    pub(super) fn dashboard(&self) -> Vec<Job> {
        self.jobs
            .iter()
            .filter(|job| matches!(job.result, JobResult::Pending) && !job.operation.automatic())
            .cloned()
            .collect()
    }

    pub(super) fn begin(&mut self, id: Uuid) -> Option<Job> {
        self.prune();
        self.begin_kind(id, false)
    }

    pub(super) fn claim_automatic(&mut self) -> Option<Job> {
        self.prune();
        if self
            .jobs
            .iter()
            .any(|job| job.operation.automatic() && matches!(job.result, JobResult::Running))
        {
            return None;
        }
        let id = self
            .jobs
            .iter()
            .find(|job| job.operation.automatic() && matches!(job.result, JobResult::Pending))?
            .id;
        self.begin_kind(id, true)
    }

    fn begin_kind(&mut self, id: Uuid, automatic: bool) -> Option<Job> {
        let pos = self.jobs.iter().position(|j| {
            j.id == id
                && j.operation.automatic() == automatic
                && matches!(j.result, JobResult::Pending)
        })?;
        let job = &self.jobs[pos];
        if !self.allowed(job.host.id, &job.operation) || !self.same_host(&job.host) {
            self.finish(id, "denied", "权限已关闭或主机不再可用".into());
            return None;
        }
        let job = &mut self.jobs[pos];
        job.result = JobResult::Running;
        use crate::system::logging::{self, Event};
        match job.operation {
            Operation::AutoConnect => logging::record_mcp(Event::McpAutoConnect, id),
            Operation::Execute(_) => logging::record_mcp(Event::McpRemoteCommand, id),
            Operation::Upload { .. } => logging::record_mcp(Event::McpUpload, id),
            _ => {}
        }
        Some(job.clone())
    }

    pub(super) fn deny(&mut self, id: Uuid) {
        if self
            .jobs
            .iter()
            .any(|j| j.id == id && matches!(j.result, JobResult::Pending))
        {
            self.finish(id, "denied", "用户拒绝了此次请求".into());
        }
    }

    pub(super) fn finish(&mut self, id: Uuid, status: &'static str, text: String) {
        if let Some(job) = self.jobs.iter_mut().find(|j| j.id == id) {
            if job.operation.automatic() {
                use crate::system::logging::{self, Event};
                let event = match status {
                    "completed" | "connection_opening" => Event::McpCompleted,
                    "denied" | "expired" => Event::McpDenied,
                    _ => Event::McpFailed,
                };
                logging::record_mcp(event, id);
            }
            job.created = Instant::now();
            job.result = JobResult::Done { status, text };
        }
    }

    fn schedule(&mut self, host: i64, operation: Operation) -> Result<Value, &'static str> {
        self.prune();
        if !self.allowed(host, &operation) {
            return Err("未授权此操作或主机");
        }
        if self.jobs.len() >= MAX_JOBS {
            if let Some(index) = self
                .jobs
                .iter()
                .position(|j| matches!(j.result, JobResult::Done { .. }))
            {
                self.jobs.remove(index);
            } else {
                return Err("等待确认的请求太多");
            }
        }
        let host = self
            .snapshot
            .hosts
            .iter()
            .find(|h| h.id == host)
            .cloned()
            .ok_or("主机不存在")?;
        let id = Uuid::new_v4();
        let automatic = operation.automatic();
        self.jobs.push_back(Job {
            id,
            host,
            operation,
            created: Instant::now(),
            result: JobResult::Pending,
        });
        Ok(
            json!({"request_id": id.to_string(), "status": if automatic { "queued" } else { "waiting_for_user" }, "message": if automatic { "已进入授权操作队列" } else { "请在 oShell 确认" }}),
        )
    }

    pub(super) fn history(&self) -> Vec<(Uuid, String, &'static str, &'static str)> {
        self.jobs
            .iter()
            .rev()
            .take(20)
            .map(|job| {
                let status = match &job.result {
                    JobResult::Pending if job.operation.automatic() => "排队中",
                    JobResult::Pending => "待确认",
                    JobResult::Running => "运行中",
                    JobResult::Done { status, .. } => status,
                };
                (job.id, job.host.name.clone(), job.operation.label(), status)
            })
            .collect()
    }

    fn result(&mut self, id: Uuid) -> Result<Value, &'static str> {
        self.prune();
        let job = self
            .jobs
            .iter()
            .find(|j| j.id == id)
            .ok_or("请求不存在或已过期")?;
        if !self.allowed(job.host.id, &job.operation) || !self.same_host(&job.host) {
            return Err("权限已关闭");
        }
        Ok(match &job.result {
            JobResult::Pending => {
                json!({"status":if job.operation.automatic() {"queued"} else {"waiting_for_user"}})
            }
            JobResult::Running => json!({"status":"running"}),
            JobResult::Done { status, text } => json!({"status":status,"message":text}),
        })
    }
}

#[derive(Clone)]
struct Api {
    token: Arc<str>,
    authority: Arc<str>,
    data: Arc<Mutex<Policy>>,
}

pub(super) struct Service {
    pub(super) data: Arc<Mutex<Policy>>,
    pub(super) url: String,
    pub(super) token: String,
    shutdown: Option<oneshot::Sender<()>>,
}

impl Service {
    pub(super) fn start(policy: Policy) -> io::Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        listener.set_nonblocking(true)?;
        let authority = listener.local_addr()?.to_string();
        let token = format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());
        let data = Arc::new(Mutex::new(policy));
        let api = Api {
            token: Arc::from(token.as_str()),
            authority: Arc::from(authority.as_str()),
            data: data.clone(),
        };
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        let (shutdown, stopped) = oneshot::channel();
        std::thread::Builder::new()
            .name("oshell-local-mcp".into())
            .spawn(move || {
                rt.block_on(async move {
                    let Ok(listener) = tokio::net::TcpListener::from_std(listener) else {
                        return;
                    };
                    let router = Router::new()
                        .route("/mcp", post(rpc))
                        .layer(DefaultBodyLimit::max(16 * 1024))
                        .with_state(api);
                    // Cancel the listener and in-flight requests on disable, rather than draining connections.
                    tokio::select! { _ = axum::serve(listener, router) => {}, _ = stopped => {} }
                });
            })?;
        Ok(Self {
            data,
            url: format!("http://{authority}/mcp"),
            token,
            shutdown: Some(shutdown),
        })
    }
}

impl Drop for Service {
    fn drop(&mut self) {
        if let Some(stop) = self.shutdown.take() {
            let _ = stop.send(());
        }
    }
}

async fn rpc(State(api): State<Api>, headers: HeaderMap, Json(req): Json<Value>) -> Response {
    // A local-only native client needn't send Origin. Reject all browser origins and nonlocal Host.
    if headers.contains_key(header::ORIGIN)
        || headers.get(header::HOST).and_then(|h| h.to_str().ok()) != Some(&api.authority)
    {
        return StatusCode::FORBIDDEN.into_response();
    }

    let authorized = headers
        .get(header::AUTHORIZATION)
        .and_then(|h| h.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
        .is_some_and(|candidate| bool::from(candidate.as_bytes().ct_eq(api.token.as_bytes())));
    if !authorized {
        return (
            StatusCode::UNAUTHORIZED,
            [(header::WWW_AUTHENTICATE, "Bearer")],
        )
            .into_response();
    }

    if headers
        .get("mcp-protocol-version")
        .is_some_and(|version| !version.to_str().is_ok_and(|name| VERSIONS.contains(&name)))
    {
        return StatusCode::BAD_REQUEST.into_response();
    }

    if req.get("jsonrpc").and_then(Value::as_str) != Some("2.0")
        || req.get("method").and_then(Value::as_str).is_none()
    {
        return Json(error(Value::Null, -32600, "Invalid Request")).into_response();
    }
    if req.get("id").is_none() {
        return StatusCode::ACCEPTED.into_response();
    }
    if !req["id"].is_string() && !req["id"].is_number() {
        return Json(error(Value::Null, -32600, "Invalid Request")).into_response();
    }
    let mut policy = api.data.lock().unwrap_or_else(|e| e.into_inner());
    Json(dispatch(&mut policy, &req)).into_response()
}

fn error(id: Value, code: i32, message: &str) -> Value {
    json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}})
}

fn dispatch(policy: &mut Policy, req: &Value) -> Value {
    let id = req["id"].clone();
    let params = &req["params"];
    let result = match req["method"].as_str().unwrap_or_default() {
        "initialize" => {
            let protocol = params["protocolVersion"]
                .as_str()
                .filter(|v| VERSIONS.contains(v))
                .unwrap_or(VERSION);
            json!({"protocolVersion":protocol,"capabilities":{"tools":{}},"serverInfo":{"name":"oShell","version":env!("CARGO_PKG_VERSION")}})
        }
        "ping" => json!({}),
        "tools/list" => {
            let mut list = vec![];
            if policy.permissions.allows(Permission::Hosts) {
                list.push(tool(
                    "list_hosts",
                    "只列出用户已勾选授权的主机 ID 和显示名称。不返回地址、账号或凭证。",
                    json!({}),
                    &[],
                    true,
                ));
            }
            if policy.permissions.allows(Permission::Commands) {
                list.push(tool(
                    "list_command_templates",
                    "列出模板目录；只包括内置模板命令正文。",
                    json!({}),
                    &[],
                    true,
                ));
            }
            if policy.permissions.allows(Permission::Connect)
                || policy.permissions.allows(Permission::AutoConnect)
            {
                list.push(tool(
                    "request_connection",
                    "申请连接已授权主机；自动连接开关开启时无需逐次审批，SSH 的身份验证照常。",
                    json!({"host_id":{"type":"integer"}}),
                    &["host_id"],
                    false,
                ));
            }
            if policy.permissions.allows(Permission::Diagnostics) {
                list.push(tool(
                    "request_diagnostic",
                    "在指定已连接主机上申请固定只读命令；必须由用户逐条确认，不接受自定义 Shell。",
                    json!({"host_id":{"type":"integer"},"check":{"enum":["disk","uptime"]}}),
                    &["host_id", "check"],
                    true,
                ));
            }
            if policy.permissions.allows(Permission::Execute) {
                list.push(tool("request_remote_command", "在已认证、已授权的 SSH 主机执行指定远程命令。需单独开启自动远程命令权限，无逐条确认；不接受本地 Shell，不接受交互输入。", json!({"host_id":{"type":"integer"},"command":{"type":"string","maxLength":4096}}), &["host_id","command"], false));
            }
            if policy.permissions.allows(Permission::Upload) {
                list.push(tool("request_file_upload", "通过已认证 SSH 通道上传单个普通文件；本机源必须位于用户授权目录，远端目标使用绝对路径且不得存在，不覆盖。", json!({"host_id":{"type":"integer"},"source":{"type":"string"},"destination":{"type":"string"}}), &["host_id","source","destination"], false));
            }
            if policy.permissions.allows(Permission::Connect)
                || policy.permissions.allows(Permission::Diagnostics)
                || policy.permissions.allows(Permission::AutoConnect)
                || policy.permissions.allows(Permission::Execute)
                || policy.permissions.allows(Permission::Upload)
            {
                list.push(tool(
                    "get_connection_state",
                    "检查指定已授权主机是否有已认证的共享 SSH 通道，返回布尔值，不返回地址、账号和凭证。",
                    json!({"host_id":{"type":"integer"}}), &["host_id"], true,
                ));
                list.push(tool(
                    "get_request",
                    "查询本服务启动期间提交的请求及输出。",
                    json!({"request_id":{"type":"string"}}),
                    &["request_id"],
                    true,
                ));
            }
            json!({"tools":list})
        }
        "tools/call" => {
            let payload = call(
                policy,
                params["name"].as_str().unwrap_or_default(),
                &params["arguments"],
            );
            let (text, failed) = match payload {
                Ok(value) => (value.to_string(), false),
                Err(reason) => (reason.to_owned(), true),
            };
            json!({"content":[{"type":"text","text":text}],"isError":failed})
        }
        _ => return error(id, -32601, "Method not found"),
    };
    json!({"jsonrpc":"2.0","id":id,"result":result})
}

fn tool(name: &str, description: &str, props: Value, required: &[&str], read_only: bool) -> Value {
    json!({"name":name,"description":description,"inputSchema":{"type":"object","properties":props,"required":required,"additionalProperties":false},"annotations":{"readOnlyHint":read_only}})
}

fn call(policy: &mut Policy, name: &str, args: &Value) -> Result<Value, &'static str> {
    let valid_args = |keys: &[&str]| {
        args.as_object().is_some_and(|map| {
            map.len() == keys.len() && keys.iter().all(|key| map.contains_key(*key))
        })
    };
    match name {
        "list_hosts"
            if policy.permissions.allows(Permission::Hosts)
                && (args.is_null() || valid_args(&[])) =>
        {
            Ok(json!(
                policy
                    .snapshot
                    .hosts
                    .iter()
                    .filter(|host| policy.allowed.contains(&host.id) && host.review.is_some())
                    .collect::<Vec<_>>()
            ))
        }
        "list_command_templates"
            if policy.permissions.allows(Permission::Commands)
                && (args.is_null() || valid_args(&[])) =>
        {
            Ok(json!(policy.snapshot.commands))
        }
        "request_connection" if valid_args(&["host_id"]) => policy.schedule(
            args["host_id"].as_i64().ok_or("无效主机 ID")?,
            if policy.permissions.allows(Permission::AutoConnect) {
                Operation::AutoConnect
            } else {
                Operation::Connect
            },
        ),
        "request_diagnostic" if valid_args(&["host_id", "check"]) => {
            let probe = match args["check"].as_str() {
                Some("disk") => Diagnostic::Disk,
                Some("uptime") => Diagnostic::Uptime,
                _ => return Err("不支持的诊断"),
            };
            policy.schedule(
                args["host_id"].as_i64().ok_or("无效主机 ID")?,
                Operation::Diagnostic(probe),
            )
        }
        "request_remote_command" if valid_args(&["host_id", "command"]) => {
            let command = args["command"]
                .as_str()
                .filter(|s| valid_command(s))
                .ok_or("命令为空、过长或包含控制字符")?;
            policy.schedule(
                args["host_id"].as_i64().ok_or("无效主机 ID")?,
                Operation::Execute(command.to_owned()),
            )
        }
        "request_file_upload" if valid_args(&["host_id", "source", "destination"]) => {
            let host = args["host_id"].as_i64().ok_or("无效主机 ID")?;
            if !policy.permissions.allows(Permission::Upload)
                || !policy.allowed.contains(&host)
                || !policy
                    .snapshot
                    .hosts
                    .iter()
                    .any(|h| h.id == host && h.review.is_some())
            {
                return Err("未授权此操作或主机");
            }
            let raw = args["source"].as_str().ok_or("无效源文件路径")?;
            if !policy
                .upload_dirs
                .iter()
                .any(|dir| Path::new(raw).starts_with(dir))
            {
                return Err("源文件不在已授权上传目录中");
            }
            let source = source_path(raw)?;
            if !policy.upload_dirs.iter().any(|dir| source.starts_with(dir)) {
                return Err("源文件不在已授权上传目录中");
            }
            let destination = args["destination"]
                .as_str()
                .filter(|s| valid_destination(s))
                .ok_or("远端目标必须是不含 . 或 .. 的绝对文件路径")?;
            policy.schedule(
                host,
                Operation::Upload {
                    source,
                    destination: destination.to_owned(),
                },
            )
        }
        "get_connection_state" if valid_args(&["host_id"]) => {
            let host = args["host_id"].as_i64().ok_or("无效主机 ID")?;
            if !policy.allowed.contains(&host)
                || ![
                    Permission::AutoConnect,
                    Permission::Connect,
                    Permission::Execute,
                    Permission::Upload,
                    Permission::Diagnostics,
                ]
                .iter()
                .any(|p| policy.permissions.allows(*p))
            {
                return Err("未授权此操作或主机");
            }
            let entry = policy
                .snapshot
                .hosts
                .iter()
                .find(|h| h.id == host && h.review.is_some())
                .ok_or("主机不存在或配置不可用")?;
            Ok(json!({"connected": entry.connected}))
        }
        "get_request" if valid_args(&["request_id"]) => policy.result(
            args["request_id"]
                .as_str()
                .and_then(|id| Uuid::parse_str(id).ok())
                .ok_or("无效请求 ID")?,
        ),
        _ => Err("未授权的工具，或参数不匹配"),
    }
}

pub(super) fn visible_text(s: &str) -> bool {
    !s.chars().any(|c| c.is_control() || matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}'))
}
fn valid_command(s: &str) -> bool {
    !s.trim().is_empty() && s.len() <= 4096 && visible_text(s)
}

fn valid_destination(s: &str) -> bool {
    s.starts_with('/')
        && s.len() <= 4096
        && visible_text(s)
        && !s.contains('\\')
        && s[1..]
            .split('/')
            .all(|part| !part.is_empty() && !matches!(part, "." | ".."))
}

fn protected_path(path: &Path) -> bool {
    path.components().any(|part| {
        let value = part.as_os_str().to_string_lossy().to_ascii_lowercase();
        matches!(
            value.as_str(),
            ".ssh"
                | ".gnupg"
                | ".aws"
                | ".kube"
                | "keychains"
                | "oshell"
                | "oshell-dev"
                | ".oshell"
        )
    }) || {
        let config = crate::config::config_path();
        config
            .as_deref()
            .and_then(Path::parent)
            .is_some_and(|dir| path.starts_with(dir))
    } || {
        let name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_ascii_lowercase();
        name == ".env"
            || name.starts_with(".env.")
            || name.starts_with("id_rsa")
            || name.starts_with("id_ed25519")
            || name.starts_with("id_ecdsa")
            || name.starts_with("id_dsa")
            || [".pem", ".key", ".pfx", ".p12"]
                .iter()
                .any(|suffix| name.ends_with(suffix))
    }
}

pub(super) fn authorize_dir(raw: &str) -> Result<PathBuf, &'static str> {
    let path = Path::new(raw);
    if !path.is_absolute() || !visible_text(raw) || raw.len() > 4096 {
        return Err("请输入有效的绝对目录路径");
    }
    let path = path.canonicalize().map_err(|_| "无法读取此目录")?;
    if !path.is_dir()
        || path.parent().is_none()
        || std::env::home_dir()
            .and_then(|p| p.canonicalize().ok())
            .as_ref()
            == Some(&path)
        || protected_path(&path)
    {
        return Err("禁止授权根目录、整个用户目录或凭证目录");
    }
    Ok(path)
}

pub(super) fn source_path(raw: &str) -> Result<PathBuf, &'static str> {
    let path = Path::new(raw);
    if !path.is_absolute()
        || !visible_text(raw)
        || raw.len() > 4096
        || path
            .components()
            .any(|p| matches!(p, std::path::Component::ParentDir))
    {
        return Err("源文件必须是有效绝对路径");
    }
    // Disallow links and non-regular files. Revalidate the canonical source
    // again when dispatching it, since the filesystem may change after queueing.
    if protected_path(path) || !std::fs::symlink_metadata(path).is_ok_and(|m| m.is_file()) {
        return Err("仅允许上传非凭证普通文件");
    }
    let path = path.canonicalize().map_err(|_| "无法读取源文件")?;
    if protected_path(&path) || !std::fs::symlink_metadata(&path).is_ok_and(|m| m.is_file()) {
        return Err("仅允许上传非凭证普通文件");
    }
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> Policy {
        let mut policy = Policy::default();
        policy.snapshot.hosts.push(Host {
            id: 17,
            name: "测试主机".into(),
            review: Some("fixture route".into()),
            connected: false,
        });
        policy
    }

    #[test]
    fn tools_are_hidden_and_connections_require_both_scopes() {
        let mut policy = fixture();
        let list = || json!({"jsonrpc":"2.0","id":1,"method":"tools/list"});
        assert_eq!(dispatch(&mut policy, &list())["result"]["tools"], json!([]));
        assert!(call(&mut policy, "list_hosts", &json!({})).is_err());
        policy.permissions.set(Permission::Hosts, true);
        assert_eq!(
            call(&mut policy, "list_hosts", &json!({})).unwrap(),
            json!([])
        );
        let args = json!({"host_id":17});
        assert!(call(&mut policy, "request_connection", &args).is_err());
        policy.permissions.set(Permission::Connect, true);
        assert!(call(&mut policy, "request_connection", &args).is_err());
        policy.allowed.insert(17);
        assert_eq!(
            call(&mut policy, "list_hosts", &json!({})).unwrap(),
            json!([{"id":17,"name":"测试主机"}])
        );
        let result = call(&mut policy, "request_connection", &args).unwrap();
        let job = Uuid::parse_str(result["request_id"].as_str().unwrap()).unwrap();
        assert_eq!(result["status"], "waiting_for_user");
        policy.permissions.set(Permission::Connect, false);
        assert!(policy.begin(job).is_none());
        assert!(policy.result(job).is_err());
    }

    #[test]
    fn diagnostic_only_accepts_named_operations_and_cannot_replay_approval() {
        let mut policy = fixture();
        policy.permissions.set(Permission::Diagnostics, true);
        policy.allowed.insert(17);
        assert!(
            call(
                &mut policy,
                "request_diagnostic",
                &json!({"host_id":17,"check":"echo ignored"})
            )
            .is_err()
        );
        assert!(
            call(
                &mut policy,
                "request_diagnostic",
                &json!({"host_id":17,"check":"disk","command":"echo ignored"})
            )
            .is_err()
        );
        let result = call(
            &mut policy,
            "request_diagnostic",
            &json!({"host_id":17,"check":"disk"}),
        )
        .unwrap();
        let id = Uuid::parse_str(result["request_id"].as_str().unwrap()).unwrap();
        assert_eq!(policy.result(id).unwrap()["status"], "waiting_for_user");
        let job = policy.begin(id).unwrap();
        assert!(matches!(
            job.operation,
            Operation::Diagnostic(Diagnostic::Disk)
        ));
        assert!(policy.begin(id).is_none());
        policy.finish(id, "completed", "disk fixture".into());
        assert_eq!(policy.result(id).unwrap()["message"], "disk fixture");
    }

    #[test]
    fn automatic_permissions_are_opt_in_scoped_serial_and_not_human_approval() {
        let mut policy = fixture();
        let args = json!({"host_id":17,"command":"docker compose up -d && docker ps"});
        let list = json!({"jsonrpc":"2.0","id":1,"method":"tools/list"});
        assert!(
            !dispatch(&mut policy, &list)
                .to_string()
                .contains("request_remote_command")
        );
        assert!(call(&mut policy, "request_remote_command", &args).is_err());
        policy.permissions.set(Permission::Execute, true);
        assert!(call(&mut policy, "request_remote_command", &args).is_err());
        policy.allowed.insert(17);
        assert!(
            call(
                &mut policy,
                "request_remote_command",
                &json!({"host_id":18,"command":"echo ignored"})
            )
            .is_err()
        );
        assert!(
            call(
                &mut policy,
                "request_remote_command",
                &json!({"host_id":17,"command":"echo bad\nrm -rf ignored"})
            )
            .is_err()
        );
        assert!(
            call(
                &mut policy,
                "request_remote_command",
                &json!({"host_id":17,"command":"echo ignored","local":true})
            )
            .is_err()
        );
        let first = call(&mut policy, "request_remote_command", &args).unwrap();
        let id = Uuid::parse_str(first["request_id"].as_str().unwrap()).unwrap();
        assert_eq!(first["status"], "queued");
        assert!(policy.dashboard().is_empty());
        assert!(policy.begin(id).is_none());
        let second = call(&mut policy, "request_remote_command", &args).unwrap();
        let id2 = Uuid::parse_str(second["request_id"].as_str().unwrap()).unwrap();
        assert_eq!(policy.claim_automatic().unwrap().id, id);
        assert!(policy.claim_automatic().is_none());
        assert_eq!(policy.result(id).unwrap()["status"], "running");
        policy.finish(id, "completed", "simulated exit 0".into());
        assert_eq!(policy.result(id).unwrap()["message"], "simulated exit 0");
        policy.permissions.set(Permission::Execute, false);
        assert!(policy.claim_automatic().is_none());
        assert!(policy.result(id2).is_err());
        policy.permissions.set(Permission::Execute, true);
        assert_eq!(policy.result(id2).unwrap()["status"], "denied");
    }

    #[test]
    fn connection_is_manual_unless_auto_connect_is_explicit_and_routes_are_bound() {
        let mut policy = fixture();
        policy.permissions.set(Permission::Connect, true);
        policy.allowed.insert(17);
        let args = json!({"host_id":17});
        let manual = call(&mut policy, "request_connection", &args).unwrap();
        assert_eq!(manual["status"], "waiting_for_user");
        assert!(policy.claim_automatic().is_none());
        policy.permissions.set(Permission::AutoConnect, true);
        let automatic = call(&mut policy, "request_connection", &args).unwrap();
        assert_eq!(automatic["status"], "queued");
        let id = Uuid::parse_str(automatic["request_id"].as_str().unwrap()).unwrap();
        policy.snapshot.hosts[0].review = Some("changed endpoint".into());
        assert!(policy.claim_automatic().is_none());
        assert!(policy.result(id).is_err());
        assert!(policy.dashboard().is_empty());
        assert_eq!(
            call(&mut policy, "get_connection_state", &args).unwrap()["connected"],
            false
        );
        policy.snapshot.hosts[0].connected = true;
        assert_eq!(
            call(&mut policy, "get_connection_state", &args).unwrap()["connected"],
            true
        );
    }

    #[test]
    fn upload_scope_rejects_outside_paths_credentials_and_overwrite_style_destinations() {
        let mut policy = fixture();
        let dir = tempfile::tempdir().unwrap();
        let inside = dir.path().join("allowed");
        std::fs::create_dir(&inside).unwrap();
        let source = inside.join("image.tar");
        std::fs::write(&source, b"fixture").unwrap();
        let outside = dir.path().join("outside.tar");
        std::fs::write(&outside, b"fixture").unwrap();
        let secret = inside.join("identity.pem");
        std::fs::write(&secret, b"fixture").unwrap();
        let args = |source: &Path, destination: &str| json!({"host_id":17,"source":source,"destination":destination});
        policy.allowed.insert(17);
        assert!(
            call(
                &mut policy,
                "request_file_upload",
                &args(&source, "/tmp/image.tar")
            )
            .is_err()
        );
        policy.permissions.set(Permission::Upload, true);
        assert!(
            call(
                &mut policy,
                "request_file_upload",
                &args(&source, "/tmp/image.tar")
            )
            .is_err()
        );
        policy
            .upload_dirs
            .insert(authorize_dir(inside.to_str().unwrap()).unwrap());
        assert!(
            call(
                &mut policy,
                "request_file_upload",
                &args(&outside, "/tmp/image.tar")
            )
            .is_err()
        );
        assert!(
            call(
                &mut policy,
                "request_file_upload",
                &args(&secret, "/tmp/image.tar")
            )
            .is_err()
        );
        assert!(
            call(
                &mut policy,
                "request_file_upload",
                &args(&source, "../image.tar")
            )
            .is_err()
        );
        assert!(
            call(
                &mut policy,
                "request_file_upload",
                &args(&source, "/tmp/../image.tar")
            )
            .is_err()
        );
        assert!(call(&mut policy, "request_file_upload", &json!({"host_id":17,"source":source,"destination":"/tmp/image.tar","overwrite":true})).is_err());
        #[cfg(unix)]
        {
            let link = inside.join("link.tar");
            std::os::unix::fs::symlink(&outside, &link).unwrap();
            assert!(
                call(
                    &mut policy,
                    "request_file_upload",
                    &args(&link, "/tmp/image.tar")
                )
                .is_err()
            );
        }
        let queued = call(
            &mut policy,
            "request_file_upload",
            &args(&source, "/tmp/image.tar"),
        )
        .unwrap();
        assert_eq!(queued["status"], "queued");
        let id = Uuid::parse_str(queued["request_id"].as_str().unwrap()).unwrap();
        policy.upload_dirs.clear();
        assert!(policy.claim_automatic().is_none());
        policy.upload_dirs.insert(inside);
        assert_eq!(policy.result(id).unwrap()["status"], "denied");
    }

    #[test]
    fn loopback_auth_and_transport() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let service = Service::start(fixture()).unwrap();
        assert!(service.url.starts_with("http://127.0.0.1:"));
        runtime.block_on(async {
            let client = reqwest::Client::builder().no_proxy().timeout(Duration::from_secs(3)).build().unwrap();
            let init = json!({"jsonrpc":"2.0","id":9,"method":"initialize","params":{"protocolVersion":"2025-11-25"}});
            let request = || client.post(&service.url).json(&init);
            assert_eq!(request().send().await.unwrap().status(), 401);
            assert_eq!(request().bearer_auth("wrong").send().await.unwrap().status(), 401);
            assert_eq!(request().bearer_auth(&service.token).header("Origin","https://invalid.example").send().await.unwrap().status(), 403);
            assert_eq!(request().bearer_auth(&service.token).header("Host","invalid.example").send().await.unwrap().status(), 403);
            let resp: Value = request().bearer_auth(&service.token).send().await.unwrap().json().await.unwrap();
            assert_eq!(resp["result"]["protocolVersion"], "2025-11-25");
            let status = client.post(&service.url).bearer_auth(&service.token)
                .json(&json!({"jsonrpc":"2.0","method":"notifications/initialized"}))
                .send().await.unwrap().status();
            assert_eq!(status, 202);
        });
    }
}
