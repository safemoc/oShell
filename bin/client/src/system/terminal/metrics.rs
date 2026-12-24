use std::{
    io::{Read, Seek},
    path::PathBuf,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

use crate::system::ssh::Endpoint;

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
