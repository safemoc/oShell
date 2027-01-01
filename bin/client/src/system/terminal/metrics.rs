use std::{
    io::{Read, Seek},
    path::PathBuf,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

use crate::system::ssh::{Endpoint, HostHardware, HostSystem};

#[derive(Debug, Clone)]
pub(crate) enum Target {
    Local,
    Remote { socket: PathBuf, endpoint: Endpoint },
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Sample {
    pub cpu: Option<Cpu>,
    pub memory: Option<(u64, u64)>,
    pub disk: Option<(u64, u64)>,
    pub network: Option<(u64, u64)>,
    pub uptime: Option<u64>,
    pub cores: Option<u64>,
    pub system: Option<String>,
    pub cpu_parts: Option<[u64; 3]>,
    pub load: Option<[f32; 3]>,
    pub memory_parts: Option<[u64; 4]>,
    pub swap: Option<(u64, u64)>,
    pub mounts: Vec<(String, u64, u64)>,
    pub interfaces: Vec<(String, u64, u64)>,
    pub process_clock: Option<(u64, f64)>,
    pub processes: Vec<Process>,
    pub processes_limited: bool,
    pub process_count: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Service {
    pub name: String,
    pub display_name: Option<String>,
    pub state: ServiceState,
    pub start_mode: Option<String>,
    pub uptime: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum ServiceState {
    Failed,
    Running,
    Active,
    Starting,
    Paused,
    Stopping,
    Stopped,
    Unloaded,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ServiceSnapshot {
    pub manager: ServiceManager,
    pub services: Vec<Service>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ServiceManager {
    Systemd,
    Windows,
    Launchd,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ResourceAction {
    Details,
    Start,
    Stop,
    Restart,
    Enable,
    Disable,
}

#[derive(Debug, Clone)]
pub(crate) enum MonitorResource {
    Service(ServiceManager, Service),
    Interface(String),
}

impl MonitorResource {
    pub(crate) fn name(&self) -> &str {
        match self {
            Self::Service(_, s) => &s.name,
            Self::Interface(name) => name,
        }
    }
    pub(crate) fn actions(&self) -> Vec<ResourceAction> {
        use ResourceAction::*;
        use ServiceState::*;
        match self {
            Self::Service(manager, service) => {
                let mut actions = vec![Details];
                let masked = service
                    .start_mode
                    .as_deref()
                    .is_some_and(|m| m.starts_with("masked") || m == "Disabled");
                let template = service.name.ends_with("@.service");
                if !template
                    && !masked
                    && !matches!(service.state, Running | Active | Starting | Stopping)
                {
                    actions.push(Start);
                }
                if matches!(service.state, Running | Active | Paused | Starting) {
                    actions.push(Stop);
                }
                if !template
                    && !masked
                    && *manager != ServiceManager::Launchd
                    && matches!(service.state, Running | Active | Failed | Paused)
                {
                    actions.push(Restart);
                }
                if *manager == ServiceManager::Systemd {
                    match service.start_mode.as_deref() {
                        Some("disabled") => actions.push(Enable),
                        Some("enabled" | "enabled-runtime") => actions.push(Disable),
                        _ => {}
                    }
                }
                actions
            }
            Self::Interface(name) => {
                if matches!(name.as_str(), "lo" | "lo0") {
                    vec![Details]
                } else {
                    vec![Details, Enable, Disable]
                }
            }
        }
    }
}
impl Target {
    pub(crate) fn resource_action(
        &self,
        resource: &MonitorResource,
        action: ResourceAction,
    ) -> Result<String, String> {
        if !resource.actions().contains(&action) {
            return Err("当前状态不支持该操作".into());
        }
        commands::resource_action(self, resource, action)
    }
}

pub(crate) fn collect_services(target: Target) -> Result<ServiceSnapshot, String> {
    commands::services(&target)
}

#[derive(Debug, Clone, Copy)]
pub(crate) enum Cpu {
    Ticks { busy: u64, total: u64 },
    Percent(f32),
}

#[derive(Debug, Clone)]
pub(crate) struct Process {
    pub pid: u32,
    pub start: u64,
    pub ticks: u64,
    pub memory: u64,
    pub name: String,
}

#[path = "metric_commands.rs"]
mod commands;

impl Target {
    // Only fixed probes travel over the existing SSH control connection.
    pub(crate) fn account_names(&self, groups: bool) -> Vec<String> {
        let (database, file) = if groups {
            ("group", "/etc/group")
        } else {
            ("passwd", "/etc/passwd")
        };
        self.call("getent", &[database], false)
            .or_else(|| self.call("cat", &[file], false))
            .unwrap_or_default()
            .lines()
            .filter_map(|line| line.split_once(':'))
            .map(|(name, _)| name)
            .filter(|name| {
                !name.is_empty()
                    && !name.starts_with('-')
                    && name
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b))
            })
            .take(8192)
            .map(str::to_owned)
            .collect()
    }
}

/// Detect OS once for each successfully authenticated terminal session.
/// Wait briefly for the OpenSSH master socket; never fall back to a fresh
/// authentication if it is absent/closed.
pub(crate) fn detect_host_system(target: Target) -> HostSystem {
    if let Target::Remote { socket, .. } = &target {
        let deadline = Instant::now() + Duration::from_secs(2);
        while !socket.exists() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(50));
        }
        if !socket.exists() {
            return HostSystem::Unknown;
        }
    }
    commands::host_system(&target)
}

pub(crate) fn detect_host_hardware(target: Target, system: HostSystem) -> HostHardware {
    commands::host_hardware(&target, system)
}

pub(crate) fn collect(target: Target) -> Result<Sample, String> {
    commands::sample(&target)
}

pub(crate) fn approved_diagnostic(
    target: Target,
    probe: crate::business::mcp::Diagnostic,
) -> Result<String, String> {
    commands::approved_diagnostic(&target, probe)
}

fn run(mut command: Command, allow_partial: bool) -> Result<String, String> {
    let mut output = tempfile::tempfile().map_err(|_| "无法创建采样缓冲")?;
    let mut child = command
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(output.try_clone().map_err(|_| "无法创建采样缓冲")?)
        .spawn()
        .map_err(|_| "无法启动监控采样")?;
    let deadline = Instant::now() + Duration::from_secs(6);
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(25)),
            result => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(if result.is_err() {
                    "监控采样失败"
                } else {
                    "监控采样超时"
                }
                .into());
            }
        }
    };
    if !status.success() && (!allow_partial || status.code() != Some(1)) {
        return Err("无法采集指标：设备不支持或 SSH 共享通道已断开".into());
    }
    output.rewind().map_err(|_| "无法读取采样数据")?;
    let mut bytes = Vec::new();
    output
        .take(1024 * 1024 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "无法读取采样数据")?;
    if bytes.len() > 1024 * 1024 {
        return Err("监控采样数据超出上限".into());
    }
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ProcessAction {
    Details,
    Terminate,
    Stop,
    Resume,
    Kill,
}

impl Target {
    pub(crate) fn process_action(
        &self,
        pid: u32,
        start: u64,
        action: ProcessAction,
    ) -> Result<String, String> {
        if pid == 0 || (pid == 1 && action != ProcessAction::Details) {
            return Err("无法操作系统初始进程".into());
        }
        // The Windows collector uses a distinct process identity. Never send
        // Linux /proc commands to a Windows system (including a local Git Bash).
        if self.is_windows_monitor_target() {
            if action != ProcessAction::Details {
                return Err("Windows 当前仅支持读取进程详情。".into());
            }
            return commands::windows_process_details(self, pid, start)
                .ok_or_else(|| "该进程已退出、PID 已被复用，或当前用户无权读取。".into());
        }
        let operation = match action {
            ProcessAction::Details => "DETAILS",
            ProcessAction::Terminate => "TERM",
            ProcessAction::Stop => "STOP",
            ProcessAction::Resume => "CONT",
            ProcessAction::Kill => "KILL",
        };
        // Strip through the final ')' since comm can contain spaces and parentheses.
        // Field 22 is the start time, the same identity used by the CPU sampler.
        let script = r#"
pid=$1
expected=$2
op=$3
stat=$(cat /proc/$pid/stat 2>/dev/null) || { echo gone; exit; }
set -f
set -- ${stat##*) }
[ "${20}" = "$expected" ] || { echo gone; exit; }
if [ "$op" = DETAILS ]; then
    echo details
    ps -ww -p "$pid" -o user=,ppid=,stat=,etime=,args= | head -c 4096
elif kill -"$op" "$pid" 2>/dev/null; then
    echo sent
else
    echo denied
fi"#;
        let output = self
            .call(
                "sh",
                &[
                    "-c",
                    script,
                    "oshell",
                    &pid.to_string(),
                    &start.to_string(),
                    operation,
                ],
                false,
            )
            .ok_or("进程操作失败，请检查连接和系统支持。")?;
        match output.trim() {
            "sent" => Ok("信号已发送".into()),
            "gone" => Err("进程已退出或 PID 已被复用。".into()),
            "denied" => Err("进程已退出或当前用户没有操作权限。".into()),
            value => value
                .strip_prefix("details\n")
                .map(|s| s.chars().filter(|c| !c.is_control()).collect())
                .ok_or_else(|| "无法读取进程详情。".into()),
        }
    }
}

#[cfg(all(test, target_os = "linux"))]
#[test]
fn process_actions_check_identity_and_control_a_disposable_child() {
    use ProcessAction::*;
    use std::os::unix::process::ExitStatusExt;
    for (action, signal) in [(Terminate, 15), (Kill, 9)] {
        let mut child = Command::new("sleep").arg("30").spawn().unwrap();
        let pid = child.id();
        let result = std::panic::catch_unwind(|| {
            let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap();
            let start = stat
                .split_whitespace()
                .nth(21)
                .unwrap()
                .parse::<u64>()
                .unwrap();
            let send = |action| Target::Local.process_action(pid, start, action).unwrap();
            assert!(
                Target::Local
                    .process_action(pid, start + 1, Terminate)
                    .is_err()
            );
            assert!(send(Details).contains("sleep"));
            send(Stop);
            assert!(
                std::fs::read_to_string(format!("/proc/{pid}/stat"))
                    .unwrap()
                    .contains(") T ")
            );
            send(Resume);
            send(action);
        });
        if result.is_err() {
            let _ = child.kill();
        }
        let status = child.wait().unwrap();
        result.unwrap();
        assert_eq!(status.signal(), Some(signal));
    }
}

#[cfg(test)]
#[test]
fn monitor_resource_actions_match_service_state_and_protect_loopback() {
    use ResourceAction::*;
    let resource = |manager, state, mode| {
        MonitorResource::Service(
            manager,
            Service {
                name: "fixture.service".into(),
                display_name: None,
                state,
                start_mode: Some(mode),
                uptime: None,
            },
        )
    };
    let running = resource(
        ServiceManager::Systemd,
        ServiceState::Running,
        "enabled".into(),
    );
    assert_eq!(running.actions(), vec![Details, Stop, Restart, Disable]);
    let stopped = resource(
        ServiceManager::Systemd,
        ServiceState::Stopped,
        "disabled".into(),
    );
    assert_eq!(stopped.actions(), vec![Details, Start, Enable]);
    let masked = resource(
        ServiceManager::Systemd,
        ServiceState::Unloaded,
        "masked".into(),
    );
    assert_eq!(masked.actions(), vec![Details]);
    let mac = resource(ServiceManager::Launchd, ServiceState::Running, "-".into());
    assert_eq!(mac.actions(), vec![Details, Stop]);
    assert_eq!(
        MonitorResource::Interface("lo".into()).actions(),
        vec![Details]
    );
    assert_eq!(
        MonitorResource::Interface("eth0".into()).actions(),
        vec![Details, Enable, Disable]
    );
}

#[cfg(all(test, target_os = "linux"))]
#[test]
fn monitor_resource_reads_real_interface_without_mutation() {
    let result = Target::Local.resource_action(
        &MonitorResource::Interface("lo".into()),
        ResourceAction::Details,
    );
    if let Ok(info) = result {
        assert!(info.contains("lo:"));
    }
    assert!(
        Target::Local
            .resource_action(
                &MonitorResource::Interface("lo".into()),
                ResourceAction::Disable
            )
            .is_err()
    );
}
