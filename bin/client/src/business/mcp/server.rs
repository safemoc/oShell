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
}

#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Permissions {
    hosts: bool,
    commands: bool,
    connect: bool,
    diagnostics: bool,
}

impl Permissions {
    pub(super) fn allows(&self, permission: Permission) -> bool {
        match permission {
            Permission::Hosts => self.hosts,
            Permission::Commands => self.commands,
            Permission::Connect => self.connect,
            Permission::Diagnostics => self.diagnostics,
        }
    }

    pub(super) fn set(&mut self, permission: Permission, enabled: bool) {
        match permission {
            Permission::Hosts => self.hosts = enabled,
            Permission::Commands => self.commands = enabled,
            Permission::Connect => self.connect = enabled,
            Permission::Diagnostics => self.diagnostics = enabled,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct Host {
    pub(crate) id: i64,
    pub(crate) name: String,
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

#[derive(Debug, Clone, Copy)]
pub(super) enum Operation {
    Connect,
    Diagnostic(Diagnostic),
}

impl Operation {
    fn permission(self) -> Permission {
        match self {
            Self::Connect => Permission::Connect,
            Self::Diagnostic(_) => Permission::Diagnostics,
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
}

impl Policy {
    fn allowed(&self, host: i64, operation: Operation) -> bool {
        self.permissions.allows(operation.permission())
            && self.allowed.contains(&host)
            && self.snapshot.hosts.iter().any(|entry| entry.id == host)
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
                        .any(|host| host.id == job.host.id))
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
        self.jobs
            .retain(|job| now.duration_since(job.created) < Duration::from_secs(600));
    }

    pub(super) fn dashboard(&self) -> Vec<Job> {
        self.jobs
            .iter()
            .filter(|job| matches!(job.result, JobResult::Pending))
            .cloned()
            .collect()
    }

    pub(super) fn begin(&mut self, id: Uuid) -> Option<Job> {
        self.prune();
        let pos = self
            .jobs
            .iter()
            .position(|j| j.id == id && matches!(j.result, JobResult::Pending))?;
        let job = &self.jobs[pos];
        if !self.allowed(job.host.id, job.operation) {
            self.finish(id, "denied", "权限已关闭或主机不再可用".into());
            return None;
        }
        let job = &mut self.jobs[pos];
        job.result = JobResult::Running;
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
            job.result = JobResult::Done { status, text };
        }
    }

    fn schedule(&mut self, host: i64, operation: Operation) -> Result<Value, &'static str> {
        self.prune();
        if !self.allowed(host, operation) {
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
        self.jobs.push_back(Job {
            id,
            host,
            operation,
            created: Instant::now(),
            result: JobResult::Pending,
        });
        Ok(
            json!({"request_id": id.to_string(), "status": "waiting_for_user", "message": "请在 oShell 确认"}),
        )
    }

    fn result(&mut self, id: Uuid) -> Result<Value, &'static str> {
        self.prune();
        let job = self
            .jobs
            .iter()
            .find(|j| j.id == id)
            .ok_or("请求不存在或已过期")?;
        if !self.allowed(job.host.id, job.operation) {
            return Err("权限已关闭");
        }
        Ok(match &job.result {
            JobResult::Pending => json!({"status":"waiting_for_user"}),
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
                    "列出主机 ID 和显示名称。不返回地址、账号或凭证。",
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
            if policy.permissions.allows(Permission::Connect) {
                list.push(tool(
                    "request_connection",
                    "申请连接指定授权主机；必须由用户在 oShell 确认。",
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
            if policy.permissions.allows(Permission::Connect)
                || policy.permissions.allows(Permission::Diagnostics)
            {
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
            Ok(json!(policy.snapshot.hosts))
        }
        "list_command_templates"
            if policy.permissions.allows(Permission::Commands)
                && (args.is_null() || valid_args(&[])) =>
        {
            Ok(json!(policy.snapshot.commands))
        }
        "request_connection" if valid_args(&["host_id"]) => policy.schedule(
            args["host_id"].as_i64().ok_or("无效主机 ID")?,
            Operation::Connect,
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
        "get_request" if valid_args(&["request_id"]) => policy.result(
            args["request_id"]
                .as_str()
                .and_then(|id| Uuid::parse_str(id).ok())
                .ok_or("无效请求 ID")?,
        ),
        _ => Err("未授权的工具，或参数不匹配"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> Policy {
        let mut policy = Policy::default();
        policy.snapshot.hosts.push(Host {
            id: 17,
            name: "测试主机".into(),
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
            json!([{"id":17,"name":"测试主机"}])
        );
        let args = json!({"host_id":17});
        assert!(call(&mut policy, "request_connection", &args).is_err());
        policy.permissions.set(Permission::Connect, true);
        assert!(call(&mut policy, "request_connection", &args).is_err());
        policy.allowed.insert(17);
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
