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
