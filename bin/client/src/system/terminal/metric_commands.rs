use super::{
    Cpu, MonitorResource, Process, ResourceAction, Sample, Service, ServiceManager,
    ServiceSnapshot, ServiceState, Target, run,
};
use std::{collections::HashMap, process::Command, thread};

#[derive(Clone, Copy)]
enum Os {
    Linux,
    Mac,
    Windows,
}

impl Target {
    pub(super) fn call(&self, program: &str, args: &[&str], partial: bool) -> Option<String> {
        let mut command = match self {
            Self::Local => {
                let mut c = Command::new(program);
                c.args(args).env("LC_ALL", "C");
                c
            }
            Self::Remote { socket, endpoint } => {
                if !socket.exists() {
                    return None;
                }
                let mut c = Command::new("ssh");
                c.args([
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
                .arg(socket)
                .args(["-p", &endpoint.port.to_string()]);
                if !endpoint.user.is_empty() {
                    c.args(["-l", &endpoint.user]);
                }
                // Fixed probes or validated resource operations use this existing SSH channel.
                let invocation = if program == "sh" {
                    // Shell-quote every positional argument, including exact resource names.
                    format!(
                        "env LC_ALL=C sh -c '{}' {}",
                        args[1].replace('\'', "'\\''"),
                        args[2..]
                            .iter()
                            .map(|arg| format!("'{}'", arg.replace('\'', "'\\''")))
                            .collect::<Vec<_>>()
                            .join(" ")
                    )
                } else if program == "powershell.exe" {
                    // All PowerShell probes use an encoded UTF-16LE script; neither
                    // PowerShell nor its parent shell can reinterpret resource names.
                    format!(
                        "powershell.exe -NoProfile -NonInteractive -EncodedCommand {}",
                        args[3]
                    )
                } else {
                    format!("env LC_ALL=C {program} {}", args.join(" "))
                };
                c.args(["--", &endpoint.address]).arg(invocation);
                c
            }
        };
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x08000000);
        }
        #[cfg(not(windows))]
        let _ = &mut command;
        run(command, partial).ok().filter(|s| !s.trim().is_empty())
    }

    fn platform(&self) -> Option<Os> {
        match self {
            Self::Local if cfg!(target_os = "linux") => Some(Os::Linux),
            Self::Local if cfg!(target_os = "macos") => Some(Os::Mac),
            Self::Local if cfg!(windows) => Some(Os::Windows),
            Self::Local => None,
            Self::Remote { .. } => {
                let os = self.call("uname", &["-s"], false);
                if let Some(os) = os.as_deref() {
                    if os.lines().any(|l| l.trim() == "Linux") {
                        return Some(Os::Linux);
                    }
                    if os.lines().any(|l| l.trim() == "Darwin") {
                        return Some(Os::Mac);
                    }
                }
                let windows = self.powershell(
                    "Get-CimInstance Win32_OperatingSystem | Format-List SystemDrive",
                )?;
                windows_system_drive(&windows).then_some(Os::Windows)
            }
        }
    }

    fn powershell(&self, command: &str) -> Option<String> {
        let encoded = encoded_powershell(command);
        self.call(
            "powershell.exe",
            &["-NoProfile", "-NonInteractive", "-EncodedCommand", &encoded],
            false,
        )
    }

    pub(super) fn is_windows_monitor_target(&self) -> bool {
        matches!(self.platform(), Some(Os::Windows))
    }
}

/// Windows PowerShell 5.1 normally emits command output in the system OEM
/// encoding. The collector consumes UTF-8, so set the encoding inside the
/// actual target process (including SSH). Out-String with a wide layout avoids
/// lossy line wrapping of names in Format-List output.
fn encoded_powershell(command: &str) -> String {
    use base64::Engine as _;
    let script = format!(
        "[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false); $OutputEncoding = [Console]::OutputEncoding; $ProgressPreference = 'SilentlyContinue'; & {{ {command}\n }} | Out-String -Width 4096"
    );
    base64::engine::general_purpose::STANDARD.encode(
        script
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect::<Vec<_>>(),
    )
}

pub(super) fn host_system(target: &Target) -> crate::system::ssh::HostSystem {
    use crate::system::ssh::HostSystem;
    if let Some(kernel) = target.call("uname", &["-s"], false) {
        let system = kernel
            .lines()
            .map(HostSystem::from_kernel)
            .find(|s| *s != HostSystem::Unknown)
            .unwrap_or_default();
        if system == HostSystem::Linux {
            return target
                .call("cat", &["/etc/os-release"], false)
                .or_else(|| target.call("cat", &["/usr/lib/os-release"], false))
                .map(|report| HostSystem::from_os_release(&report))
                .unwrap_or(HostSystem::Linux);
        }
        if system != HostSystem::Unknown {
            return system;
        }
    }
    if let Some(windows) =
        target.powershell("Get-CimInstance Win32_OperatingSystem | Format-List SystemDrive")
        && windows_system_drive(&windows)
    {
        return HostSystem::Windows;
    }
    HostSystem::Unknown
}

pub(super) fn host_hardware(
    target: &Target,
    system: crate::system::ssh::HostSystem,
) -> crate::system::ssh::HostHardware {
    use crate::system::ssh::{HostHardware, HostSystem};
    let positive = |value: &str| first::<u64>(value).filter(|n| *n > 0);
    let kernel_value = |value: &str| {
        let result = clean(value.trim());
        (!result.is_empty()).then_some(result)
    };
    let disk_total = |value: &str| {
        disks(value)
            .into_iter()
            .find(|(name, _, _)| name == "/")
            .map(|(_, _, total)| total)
    };
    match system {
        HostSystem::Windows => {
            let queries = [
                "Get-CimInstance Win32_OperatingSystem | Format-List Version,TotalVisibleMemorySize,SystemDrive",
                "(Get-CimInstance Win32_ComputerSystem).NumberOfLogicalProcessors",
                "Get-CimInstance Win32_LogicalDisk -Filter 'DriveType=3' | Format-List DeviceID,Size,FreeSpace",
            ];
            let [os, cores, volumes] = gather(queries.map(|q| move || target.powershell(q)));
            let props = properties(&os);
            let data = props.first();
            let drive = data.and_then(|p| p.get("SystemDrive")).copied();
            let disk = properties(&volumes)
                .into_iter()
                .find(|p| p.get("DeviceID").copied() == drive && drive.is_some())
                .and_then(|p| p.get("Size")?.parse::<u64>().ok())
                .filter(|n| *n > 0);
            HostHardware {
                kernel: data.and_then(|p| kernel_value(p.get("Version")?)),
                logical_cores: positive(&cores),
                memory_bytes: data
                    .and_then(|p| {
                        p.get("TotalVisibleMemorySize")?
                            .parse::<u64>()
                            .ok()?
                            .checked_mul(1024)
                    })
                    .filter(|n| *n > 0),
                disk_bytes: disk,
            }
        }
        HostSystem::Macos | HostSystem::FreeBsd => {
            let memory = if system == HostSystem::Macos {
                "hw.memsize"
            } else {
                "hw.physmem"
            };
            let commands: [(&str, &[&str]); 4] = [
                ("uname", &["-sr"]),
                ("sysctl", &["-n", "hw.ncpu"]),
                ("sysctl", &["-n", memory]),
                ("df", &["-Pk", "/"]),
            ];
            let [kernel, cores, ram, disk] =
                gather(commands.map(|(p, a)| move || target.call(p, a, false)));
            HostHardware {
                kernel: kernel_value(&kernel),
                logical_cores: positive(&cores),
                memory_bytes: positive(&ram),
                disk_bytes: disk_total(&disk),
            }
        }
        HostSystem::Unknown | HostSystem::Other => HostHardware::default(),
        _ => {
            let commands: [(&str, &[&str]); 4] = [
                ("uname", &["-sr"]),
                ("getconf", &["_NPROCESSORS_ONLN"]),
                ("cat", &["/proc/meminfo"]),
                ("df", &["-Pk", "/"]),
            ];
            let [kernel, cores, ram, disk] =
                gather(commands.map(|(p, a)| move || target.call(p, a, false)));
            let memory = ram.lines().find_map(|line| {
                positive(line.strip_prefix("MemTotal:")?).and_then(|kb| kb.checked_mul(1024))
            });
            HostHardware {
                kernel: kernel_value(&kernel),
                logical_cores: positive(&cores),
                memory_bytes: memory,
                disk_bytes: disk_total(&disk),
            }
        }
    }
}

fn windows_system_drive(output: &str) -> bool {
    properties(output).iter().any(|p| {
        p.get("SystemDrive").is_some_and(|drive| {
            let bytes = drive.as_bytes();
            bytes.len() == 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':'
        })
    })
}

pub(super) fn approved_diagnostic(
    target: &Target,
    probe: crate::business::mcp::Diagnostic,
) -> Result<String, String> {
    use crate::business::mcp::Diagnostic;
    if !matches!(target, Target::Remote { .. }) {
        return Err("诊断只可使用已认证的目标 SSH 通道".into());
    }
    let output = match probe {
        Diagnostic::Disk => target.call("df", &["-h"], false),
        Diagnostic::Uptime => target.call("uptime", &[], false),
    };
    output
        .map(|s| {
            s.chars()
                .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
                .take(8192)
                .collect()
        })
        .ok_or_else(|| "诊断失败、超时或共享通道已关闭".into())
}

pub(super) fn sample(target: &Target) -> Result<Sample, String> {
    if let Target::Remote { socket, .. } = target
        && !socket.exists()
    {
        return Err("当前 SSH 会话没有可用的共享通道".into());
    }
    let result = match target
        .platform()
        .ok_or("无法识别监控目标的系统或 SSH 共享通道已断开")?
    {
        Os::Linux => linux(target),
        Os::Mac => mac(target),
        Os::Windows => windows(target),
    };
    if result.cpu.is_none()
        && result.memory.is_none()
        && result.disk.is_none()
        && result.network.is_none()
    {
        Err("未读取到可用监控数据".into())
    } else {
        Ok(result)
    }
}

// Read-only, bounded service collection, only called by the Services tab.
pub(super) fn services(target: &Target) -> Result<ServiceSnapshot, String> {
    let (manager, mut services) = match target.platform() {
        Some(Os::Linux) => {
            let script = r#"
command -v systemctl >/dev/null 2>&1 || exit 1
echo __OSHELL_UNITS__
systemctl show --type=service --all --no-pager --property=Id,ActiveState,SubState,UnitFileState,ActiveEnterTimestampMonotonic '*.service' 2>/dev/null || exit 1
echo __OSHELL_FILES__
systemctl list-unit-files --type=service --no-legend --no-pager 2>/dev/null || :
echo __OSHELL_UPTIME__
cat /proc/uptime
"#;
            let raw = target
                .call("sh", &["-c", script], false)
                .ok_or("无法读取 systemd 服务，系统可能不支持或当前用户无权限")?;
            (
                ServiceManager::Systemd,
                parse_systemd_services(&raw).ok_or("无法解析 systemd 服务列表")?,
            )
        }
        Some(Os::Windows) => {
            let raw = target
                .powershell(
                    "Get-CimInstance Win32_Service | Format-List Name,DisplayName,State,StartMode",
                )
                .ok_or("无法读取 Windows 服务，请检查当前用户权限")?;
            (ServiceManager::Windows, parse_windows_services(&raw))
        }
        Some(Os::Mac) => {
            let raw = target
                .call("launchctl", &["list"], false)
                .ok_or("无法读取 launchd 服务，请检查当前用户权限")?;
            (ServiceManager::Launchd, parse_macos_services(&raw))
        }
        None => return Err("当前系统或 SSH 共享通道不支持服务采集".into()),
    };
    services.sort_by(|a, b| a.state.cmp(&b.state).then(a.name.cmp(&b.name)));
    Ok(ServiceSnapshot { manager, services })
}

// Control only the selected resource using fixed operations and exact identities.
fn resource_name(value: &str) -> Option<String> {
    (!value.is_empty() && value.chars().count() <= 256 && !value.chars().any(char::is_control))
        .then(|| value.to_owned())
}

fn safe_unix_name(name: &str) -> bool {
    !name.starts_with('-')
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.@:-\\".contains(&b))
}

fn powershell_resource_script(
    resource: &MonitorResource,
    action: ResourceAction,
) -> Option<String> {
    use ResourceAction::*;
    let name = resource.name().replace('\'', "''");
    let operation = match resource {
        MonitorResource::Service(ServiceManager::Windows, _) => match action {
            Details => "Format-List Name,DisplayName,Status,StartType",
            Start => "Start-Service -ErrorAction Stop -PassThru",
            Stop => "Stop-Service -ErrorAction Stop -PassThru",
            Restart => "Restart-Service -ErrorAction Stop -PassThru",
            _ => return None,
        },
        MonitorResource::Interface(_) => match action {
            Details => "Format-List Name,InterfaceDescription,Status,MacAddress,LinkSpeed,ifIndex",
            Enable => "Enable-NetAdapter -Confirm:$false -ErrorAction Stop -PassThru",
            Disable => "Disable-NetAdapter -Confirm:$false -ErrorAction Stop -PassThru",
            _ => return None,
        },
        _ => return None,
    };
    let getter = if matches!(resource, MonitorResource::Interface(_)) {
        "Get-NetAdapter -IncludeHidden"
    } else {
        "Get-Service"
    };
    Some(format!(
        "$ErrorActionPreference='Stop'; $r=@({getter} | Where-Object {{ $_.Name -ceq '{name}' }}); if ($r.Count -ne 1) {{ throw 'Resource no longer available' }}; $r | {operation} | Out-String; Write-Output '__OSHELL_OK__'"
    ))
}

pub(super) fn resource_action(
    target: &Target,
    resource: &MonitorResource,
    action: ResourceAction,
) -> Result<String, String> {
    use ResourceAction::*;
    let name = resource.name();
    if resource_name(name).is_none() {
        return Err("资源名称无效".into());
    }
    let os = target.platform().ok_or("当前设备不可用或不支持该操作")?;
    let raw = match os {
        Os::Windows => {
            let script =
                powershell_resource_script(resource, action).ok_or("该系统不支持此操作")?;
            target.powershell(&script)
        }
        Os::Linux | Os::Mac => {
            if !safe_unix_name(name) {
                return Err("该资源名称不支持安全操作".into());
            }
            let script = match (resource, os, action) {
                (MonitorResource::Service(ServiceManager::Systemd, _), Os::Linux, Details) => {
                    "systemctl show --no-pager --property=Id,Description,LoadState,ActiveState,SubState,UnitFileState,MainPID -- \"$1\""
                }
                (MonitorResource::Service(ServiceManager::Systemd, _), Os::Linux, Start) => {
                    "systemctl --no-ask-password --no-block start -- \"$1\""
                }
                (MonitorResource::Service(ServiceManager::Systemd, _), Os::Linux, Stop) => {
                    "systemctl --no-ask-password --no-block stop -- \"$1\""
                }
                (MonitorResource::Service(ServiceManager::Systemd, _), Os::Linux, Restart) => {
                    "systemctl --no-ask-password --no-block restart -- \"$1\""
                }
                (MonitorResource::Service(ServiceManager::Systemd, _), Os::Linux, Enable) => {
                    "systemctl --no-ask-password enable -- \"$1\""
                }
                (MonitorResource::Service(ServiceManager::Systemd, _), Os::Linux, Disable) => {
                    "systemctl --no-ask-password disable -- \"$1\""
                }
                (MonitorResource::Service(ServiceManager::Launchd, _), Os::Mac, Details) => {
                    "launchctl list \"$1\""
                }
                (MonitorResource::Service(ServiceManager::Launchd, _), Os::Mac, Start) => {
                    "launchctl start \"$1\""
                }
                (MonitorResource::Service(ServiceManager::Launchd, _), Os::Mac, Stop) => {
                    "launchctl stop \"$1\""
                }
                (MonitorResource::Interface(_), Os::Linux, Details) => {
                    "ip -details address show dev \"$1\""
                }
                (MonitorResource::Interface(_), Os::Linux, Enable) => "ip link set dev \"$1\" up",
                (MonitorResource::Interface(_), Os::Linux, Disable) => {
                    "ip link set dev \"$1\" down"
                }
                (MonitorResource::Interface(_), Os::Mac, Details) => "ifconfig \"$1\"",
                (MonitorResource::Interface(_), Os::Mac, Enable) => "ifconfig \"$1\" up",
                (MonitorResource::Interface(_), Os::Mac, Disable) => "ifconfig \"$1\" down",
                _ => return Err("该系统不支持此操作".into()),
            };
            let script = format!("{script} && printf '\\n__OSHELL_OK__\\n'");
            target.call("sh", &["-c", &script, "oshell", name], false)
        }
    };
    let raw = raw.ok_or("操作未确认成功：请检查权限、资源状态及连接；未自动提权或重试。")?;
    let info = raw
        .trim()
        .strip_suffix("__OSHELL_OK__")
        .ok_or("未收到操作确认")?
        .trim();
    if action == Details {
        Ok(info
            .chars()
            .filter(|c| !c.is_control() || *c == '\n' || *c == '\t')
            .collect())
    } else {
        Ok("操作请求已提交，请核对刷新后的实际状态。".into())
    }
}

fn optional_clean(value: &str) -> Option<String> {
    let text = clean(value.trim());
    (!text.is_empty() && text != "-").then_some(text)
}

fn parse_systemd_services(raw: &str) -> Option<Vec<Service>> {
    use ServiceState::*;
    let (_, rest) = raw.split_once("__OSHELL_UNITS__\n")?;
    let (units, rest) = rest.split_once("__OSHELL_FILES__\n")?;
    let (files, uptime) = rest.split_once("__OSHELL_UPTIME__\n")?;
    let uptime = uptime
        .split_whitespace()
        .next()
        .and_then(|s| s.parse::<f64>().ok())
        .filter(|s| s.is_finite() && *s >= 0.0)
        .map(|s| s as u64);
    let mut rows = HashMap::new();
    for block in units.split("\n\n") {
        let fields: HashMap<_, _> = block.lines().filter_map(|l| l.split_once('=')).collect();
        let Some(name) = fields.get("Id").and_then(|v| resource_name(v)) else {
            continue;
        };
        let state = match fields.get("ActiveState").copied() {
            Some("active") if fields.get("SubState").copied() == Some("running") => Running,
            Some("active") => Active,
            Some("inactive") => Stopped,
            Some("failed") => Failed,
            Some("activating" | "reloading") => Starting,
            Some("deactivating") => Stopping,
            _ => Unknown,
        };
        let started = fields
            .get("ActiveEnterTimestampMonotonic")
            .and_then(|v| v.parse::<u64>().ok())
            .filter(|v| *v > 0);
        let duration = if matches!(state, Running | Active) {
            uptime
                .zip(started)
                .and_then(|(now, start)| now.checked_sub(start / 1_000_000))
        } else {
            None
        };
        rows.insert(
            name.clone(),
            Service {
                name,
                display_name: None,
                state,
                start_mode: fields.get("UnitFileState").and_then(|v| optional_clean(v)),
                uptime: duration,
            },
        );
    }
    for line in files.lines() {
        let mut parts = line.split_whitespace();
        let Some(name) = parts
            .next()
            .filter(|n| n.ends_with(".service"))
            .and_then(resource_name)
        else {
            continue;
        };
        let mode = parts.next().and_then(optional_clean);
        rows.entry(name.clone())
            .and_modify(|s| {
                if s.start_mode.is_none() {
                    s.start_mode = mode.clone();
                }
            })
            .or_insert(Service {
                name,
                display_name: None,
                state: Unloaded,
                start_mode: mode,
                uptime: None,
            });
    }
    Some(rows.into_values().collect())
}

fn parse_windows_services(raw: &str) -> Vec<Service> {
    use ServiceState::*;
    properties(raw)
        .into_iter()
        .filter_map(|p| {
            let name = resource_name(p.get("Name")?)?;
            let display_name = p
                .get("DisplayName")
                .and_then(|v| optional_clean(v))
                .filter(|n| n != &name);
            let state = match p.get("State").copied() {
                Some("Running") => Running,
                Some("Stopped") => Stopped,
                Some("Start Pending" | "Continue Pending") => Starting,
                Some("Stop Pending") => Stopping,
                Some("Paused" | "Pause Pending") => Paused,
                _ => Unknown,
            };
            // Win32_Service has no authoritative service start timestamp. Process
            // start times would misrepresent services sharing a single process.
            Some(Service {
                name,
                display_name,
                state,
                start_mode: p.get("StartMode").and_then(|v| optional_clean(v)),
                uptime: None,
            })
        })
        .collect()
}

fn parse_macos_services(raw: &str) -> Vec<Service> {
    use ServiceState::*;
    raw.lines()
        .filter_map(|line| {
            let mut parts = line.split_whitespace();
            let pid = parts.next()?;
            let exit = parts.next()?.parse::<i64>().ok()?;
            let name = resource_name(parts.next()?)?;
            let state = if pid.parse::<u32>().is_ok_and(|p| p > 0) {
                Running
            } else if exit != 0 {
                Failed
            } else {
                Stopped
            };
            Some(Service {
                name,
                display_name: None,
                state,
                start_mode: None,
                uptime: None,
            })
        })
        .collect()
}

fn gather<const N: usize>(jobs: [impl FnOnce() -> Option<String> + Send; N]) -> [String; N] {
    thread::scope(|scope| {
        jobs.map(|f| scope.spawn(f))
            .map(|h| h.join().ok().flatten().unwrap_or_default())
    })
}

fn linux(target: &Target) -> Sample {
    #[allow(clippy::type_complexity)]
    let commands: [(&str, &[&str]); 6] = [
        (
            "cat",
            &[
                "/proc/stat",
                "/proc/loadavg",
                "/proc/meminfo",
                "/proc/net/dev",
                "/proc/uptime",
            ],
        ),
        (
            "df",
            &[
                "-Pkl", "-x", "tmpfs", "-x", "devtmpfs", "-x", "squashfs", "-x", "efivarfs",
            ],
        ),
        ("df", &["-Pk", "/"]),
        ("getconf", &["-a"]),
        ("cat", &["/proc/[0-9]*/stat"]),
        ("uname", &["-srm"]),
    ];
    let [system, mounts, root, config, processes, uname] =
        gather(commands.map(|(program, args)| {
            move || {
                if matches!(target, Target::Local) && args == ["/proc/[0-9]*/stat"] {
                    // Pass file names as argv, not through a local shell. Proc entries may vanish.
                    let mut paths: Vec<_> = std::fs::read_dir("/proc")
                        .ok()?
                        .flatten()
                        .filter(|entry| {
                            entry
                                .file_name()
                                .to_str()
                                .is_some_and(|name| name.parse::<u32>().is_ok())
                        })
                        .map(|entry| entry.path().join("stat"))
                        .collect();
                    paths.sort_unstable();
                    if paths.is_empty() {
                        return None;
                    }
                    let mut cat = Command::new("cat");
                    cat.args(paths.into_iter().take(5001));
                    run(cat, true).ok()
                } else {
                    target.call(program, args, matches!(program, "cat" | "df"))
                }
            }
        }));
    let mut sample = parse_linux(&system, &mounts, &root, &config, &processes);
    let uname = uname.split_whitespace().collect::<Vec<_>>().join(" ");
    sample.system = (!uname.is_empty()).then(|| clean(&uname));
    sample
}

fn first<T: std::str::FromStr>(text: &str) -> Option<T> {
    text.split_whitespace().next()?.parse().ok()
}

fn parse_linux(system: &str, mounts: &str, root: &str, config: &str, processes: &str) -> Sample {
    let mut sample = Sample::default();
    let mut mem = HashMap::new();
    let mut uptime = None;
    for line in system.lines() {
        let fields: Vec<_> = line.split_whitespace().collect();
        if let Some(cpu) = line.strip_prefix("cpu ") {
            let ticks = cpu
                .split_whitespace()
                .take(8)
                .map(str::parse::<u64>)
                .collect::<Result<Vec<_>, _>>();
            if let Ok(t) = ticks
                && t.len() >= 7
                && let Some(total) = t.iter().try_fold(0u64, |a, b| a.checked_add(*b))
                && total > 0
            {
                sample.cpu = Some(Cpu::Ticks {
                    busy: total - t[3] - t[4],
                    total,
                });
                sample.cpu_parts = Some([t[0] + t[1], t[2] + t[5] + t[6], t[4]]);
            }
        } else if fields.len() == 5 && fields[3].contains('/') {
            if let (Ok(a), Ok(b), Ok(c)) = (
                fields[0].parse::<f32>(),
                fields[1].parse::<f32>(),
                fields[2].parse::<f32>(),
            ) && [a, b, c].iter().all(|x| x.is_finite() && *x >= 0.0)
            {
                sample.load = Some([a, b, c]);
            }
        } else if fields.len() == 2 && fields[0].contains('.') {
            uptime = fields[0]
                .parse::<f64>()
                .ok()
                .filter(|x| x.is_finite() && *x > 0.0);
        } else if let Some((name, rest)) = line.split_once(':') {
            let vals: Vec<_> = rest.split_whitespace().collect();
            if vals.len() >= 16 {
                if let (Ok(rx), Ok(tx)) = (vals[0].parse(), vals[8].parse())
                    && !name.trim().is_empty()
                {
                    sample.interfaces.push((clean(name.trim()), rx, tx));
                }
            } else if let Some(kib) = first::<u64>(rest).and_then(|x| x.checked_mul(1024)) {
                mem.insert(name, kib);
            }
        }
    }
    let m = |name| mem.get(name).copied();
    if let Some((total, available)) = m("MemTotal").zip(m("MemAvailable")) {
        sample.memory = total.checked_sub(available).map(|used| (used, total));
        if let (Some(free), Some(buffers), Some(cached)) = (m("MemFree"), m("Buffers"), m("Cached"))
        {
            sample.memory_parts = Some([
                free,
                available,
                buffers,
                cached
                    .saturating_add(m("SReclaimable").unwrap_or(0))
                    .saturating_sub(m("Shmem").unwrap_or(0)),
            ]);
        }
    }
    sample.swap = m("SwapTotal")
        .zip(m("SwapFree"))
        .and_then(|(t, f)| Some((t.checked_sub(f)?, t)));
    sample.mounts = disks(mounts);
    if let Some((_, used, total)) = disks(root).into_iter().find(|(name, _, _)| name == "/") {
        sample.disk = Some((used, total));
        if !sample.mounts.iter().any(|(name, _, _)| name == "/") {
            sample.mounts.insert(0, ("/".into(), used, total));
        }
    } else {
        sample.disk = sample
            .mounts
            .iter()
            .find(|(name, _, _)| name == "/")
            .map(|(_, used, total)| (*used, *total));
    }
    sample.interfaces.sort_by(|a, b| a.0.cmp(&b.0));
    sample.network = network_total(&sample.interfaces, "lo");
    let config_field = |key| {
        config
            .lines()
            .filter_map(|l| {
                let mut it = l.split_whitespace();
                (it.next()? == key)
                    .then(|| it.next())
                    .flatten()?
                    .parse::<u64>()
                    .ok()
            })
            .next()
            .filter(|n| *n > 0)
    };
    sample.process_clock = config_field("CLK_TCK").zip(uptime);
    sample.uptime = uptime.map(|seconds| seconds as u64);
    sample.cores = config_field("_NPROCESSORS_ONLN")
        .or_else(|| config_field("_NPROCESSORS_CONF"))
        .or_else(|| config_field("NPROCESSORS_ONLN"));
    if let Some(page) = config_field("PAGESIZE").or_else(|| config_field("PAGE_SIZE")) {
        let mut rows = processes.lines().filter_map(|line| process(line, page));
        sample.processes.extend(rows.by_ref().take(5000));
        sample.processes_limited = rows.next().is_some();
        sample.process_count =
            (!sample.processes.is_empty()).then_some(sample.processes.len() as u64);
    }
    sample
}

fn clean(text: &str) -> String {
    text.chars().filter(|c| !c.is_control()).take(220).collect()
}

fn process(line: &str, page_size: u64) -> Option<Process> {
    let (pid, rest) = line.split_once(" (")?;
    let (name, fields) = rest.rsplit_once(") ")?;
    let f: Vec<_> = fields.split_whitespace().take(22).collect();
    let n = |i: usize| f.get(i)?.parse::<u64>().ok();
    Some(Process {
        pid: pid.parse().ok()?,
        name: clean(name),
        start: n(19)?,
        ticks: n(11)?.checked_add(n(12)?)?,
        memory: n(21)?.checked_mul(page_size)?,
    })
}

fn disks(text: &str) -> Vec<(String, u64, u64)> {
    let mut mounts: Vec<_> = text
        .lines()
        .filter_map(|line| {
            let mut f = line.split_whitespace();
            f.next()?;
            let total = f.next()?.parse::<u64>().ok()?.checked_mul(1024)?;
            let used = f.next()?.parse::<u64>().ok()?.checked_mul(1024)?;
            if used > total || total == 0 {
                return None;
            }
            f.next()?;
            // BSD df includes inode columns; mount point follows the final percentage.
            f.next()?;
            let mount = f.collect::<Vec<_>>();
            let start = mount.iter().position(|s| s.starts_with('/')).unwrap_or(0);
            let name = clean(&mount[start..].join(" "));
            (!name.is_empty()).then_some((name, used, total))
        })
        .take(128)
        .collect();
    mounts.sort_by(|a, b| (a.0 != "/").cmp(&(b.0 != "/")).then_with(|| a.0.cmp(&b.0)));
    mounts.dedup_by(|a, b| a.0 == b.0);
    mounts
}

fn network_total(interfaces: &[(String, u64, u64)], excluded: &str) -> Option<(u64, u64)> {
    interfaces
        .iter()
        .filter(|(id, _, _)| id != excluded)
        .map(|(_, r, t)| (*r, *t))
        .reduce(|(a, b), (c, d)| (a.saturating_add(c), b.saturating_add(d)))
}

fn target_uptime(boot: Option<u64>, now: &str) -> Option<u64> {
    first::<u64>(now)?.checked_sub(boot?)
}

fn mac_process_count(top: &str) -> Option<u64> {
    top.lines()
        .filter_map(|line| first::<u64>(line.strip_prefix("Processes:")?))
        .last()
}

fn mac(target: &Target) -> Sample {
    let cmds: [(&str, &[&str]); 7] = [
        ("top", &["-l", "2", "-s", "1", "-n", "0"]),
        ("sysctl", &["-n", "hw.memsize", "hw.ncpu", "kern.boottime"]),
        ("vm_stat", &[]),
        ("df", &["-klP"]),
        ("netstat", &["-ibn"]),
        ("uname", &["-srm"]),
        ("date", &["+%s"]),
    ];
    let [top, sys, vm, disk, net, uname, now] =
        gather(cmds.map(|(p, a)| move || target.call(p, a, false)));
    let mut sys_lines = sys.lines().map(str::trim).filter(|l| !l.is_empty());
    let total_ram = sys_lines.next().and_then(|l| first::<u64>(l));
    let cores = sys_lines
        .next()
        .and_then(|l| first::<u64>(l))
        .filter(|n| *n > 0);
    let boot = sys_lines
        .next()
        .and_then(|l| l.split_once("sec = ").map(|(_, sec)| sec))
        .and_then(first::<u64>);
    let uptime = target_uptime(boot, &now);
    let process_count = mac_process_count(&top);
    let cpu = top
        .lines()
        .filter_map(|l| {
            let (_, idle) = l.strip_prefix("CPU usage:")?.rsplit_once(',')?;
            let percent = idle.trim().split_once('%')?.0.parse::<f32>().ok()?;
            (0.0..=100.0)
                .contains(&percent)
                .then_some(Cpu::Percent(100.0 - percent))
        })
        .last();
    let vm_pages = |key| {
        vm.lines().find_map(|l| {
            l.strip_prefix(key)?
                .trim()
                .trim_end_matches('.')
                .parse::<u64>()
                .ok()
        })
    };
    let page = vm
        .lines()
        .find_map(|l| first::<u64>(l.split_once("page size of ")?.1));
    let memory = total_ram.and_then(|total| {
        let available = vm_pages("Pages free:")?
            .checked_add(vm_pages("Pages inactive:")?)?
            .checked_add(vm_pages("Pages speculative:")?)?
            .checked_mul(page?)?;
        Some((total.checked_sub(available)?, total))
    });
    let mut interfaces = Vec::new();
    for l in net.lines() {
        let f: Vec<_> = l.split_whitespace().collect();
        if f.len() > 9
            && f[2].starts_with("<Link#")
            && let (Ok(rx), Ok(tx)) = (f[6].parse(), f[9].parse())
        {
            interfaces.push((clean(f[0]), rx, tx));
        }
    }
    let mounts = disks(&disk);
    let disk = mounts.first().map(|(_, used, total)| (*used, *total));
    let uname = uname.split_whitespace().collect::<Vec<_>>().join(" ");
    let system = (!uname.is_empty()).then(|| clean(&uname));
    Sample {
        cpu,
        memory,
        disk,
        network: network_total(&interfaces, "lo0"),
        uptime,
        cores,
        process_count,
        system,
        interfaces,
        mounts,
        ..Sample::default()
    }
}

const WINDOWS_PROCESS_QUERY: &str = r#"
$rows = @(Get-CimInstance Win32_Process -ErrorAction Stop | Select-Object -First 5001 |
    Where-Object { $_.CreationDate -and $_.ProcessId -gt 0 } | ForEach-Object {
        [pscustomobject]@{
            pid = [uint32]$_.ProcessId
            start = [uint64]$_.CreationDate.ToUniversalTime().Ticks
            ticks = ([uint64]$_.KernelModeTime + [uint64]$_.UserModeTime)
            memory = [uint64]$_.WorkingSetSize
            name = [string]$_.Name
        }
    })
[pscustomobject]@{
    clock = ([double][System.Diagnostics.Stopwatch]::GetTimestamp() / [System.Diagnostics.Stopwatch]::Frequency)
    processes = $rows
} | ConvertTo-Json -Compress -Depth 3
"#;

fn parse_windows_processes(raw: &str) -> Option<(f64, Vec<Process>, bool)> {
    #[derive(serde::Deserialize)]
    struct Row {
        pid: u32,
        start: u64,
        ticks: u64,
        memory: u64,
        name: String,
    }
    #[derive(serde::Deserialize)]
    struct Snapshot {
        clock: f64,
        processes: Vec<Row>,
    }
    let data: Snapshot = serde_json::from_str(raw.trim()).ok()?;
    if !data.clock.is_finite() || data.clock <= 0.0 {
        return None;
    }
    let limited = data.processes.len() > 5000;
    let processes = data
        .processes
        .into_iter()
        .take(5000)
        .filter_map(|p| {
            let name = optional_clean(&p.name)?;
            (p.pid > 0 && p.start > 0).then_some(Process {
                pid: p.pid,
                start: p.start,
                ticks: p.ticks,
                memory: p.memory,
                name,
            })
        })
        .collect();
    Some((data.clock, processes, limited))
}

/// A Windows process identity uses its UTC creation timestamp, not /proc's
/// Linux tick counter. Read-only details must match both identity fields.
pub(super) fn windows_process_details(target: &Target, pid: u32, start: u64) -> Option<String> {
    let script = format!(
        "$p = Get-CimInstance Win32_Process -Filter 'ProcessId={pid}' -ErrorAction Stop; if (!$p -or !$p.CreationDate -or [uint64]$p.CreationDate.ToUniversalTime().Ticks -ne {start}) {{ return }}; Write-Output '__OSHELL_PROCESS__'; $p | Format-List Name,ProcessId,ParentProcessId,CreationDate,ExecutablePath,CommandLine,WorkingSetSize"
    );
    let raw = target.powershell(&script)?;
    let details = raw.trim().strip_prefix("__OSHELL_PROCESS__")?.trim();
    (!details.is_empty()).then(|| details.to_owned())
}

fn windows(target: &Target) -> Sample {
    let queries = [
        "Get-CimInstance Win32_PerfFormattedData_PerfOS_Processor | Where-Object Name -eq '_Total' | Format-List PercentProcessorTime",
        "Get-CimInstance Win32_OperatingSystem | Format-List TotalVisibleMemorySize,FreePhysicalMemory,SystemDrive,Caption,Version,NumberOfProcesses",
        "Get-CimInstance Win32_LogicalDisk -Filter 'DriveType=3' | Format-List DeviceID,Size,FreeSpace",
        "Get-NetAdapterStatistics | Format-List Name,ReceivedBytes,SentBytes",
        "[long]((Get-Date) - (Get-CimInstance Win32_OperatingSystem).LastBootUpTime).TotalSeconds",
        "(Get-CimInstance Win32_ComputerSystem).NumberOfLogicalProcessors",
        WINDOWS_PROCESS_QUERY,
    ];
    let [cpu, mem, volumes, net, uptime, cpu_count, process_data] =
        gather(queries.map(|q| move || target.powershell(q)));
    let cpu = properties(&cpu)
        .first()
        .and_then(|p| p.get("PercentProcessorTime")?.parse::<f32>().ok())
        .filter(|p| (0.0..=100.0).contains(p))
        .map(Cpu::Percent);
    let mem_props = properties(&mem);
    let memory = mem_props.first().and_then(|p| {
        let total = p
            .get("TotalVisibleMemorySize")?
            .parse::<u64>()
            .ok()?
            .checked_mul(1024)?;
        let free = p
            .get("FreePhysicalMemory")?
            .parse::<u64>()
            .ok()?
            .checked_mul(1024)?;
        Some((total.checked_sub(free)?, total))
    });
    let mut mounts: Vec<_> = properties(&volumes)
        .iter()
        .filter_map(|p| {
            let total = p.get("Size")?.parse::<u64>().ok()?;
            let free = p.get("FreeSpace")?.parse::<u64>().ok()?;
            Some((clean(p.get("DeviceID")?), total.checked_sub(free)?, total))
        })
        .collect();
    mounts.sort_unstable();
    let drive = mem_props
        .first()
        .and_then(|p| p.get("SystemDrive"))
        .copied();
    let disk = mounts
        .iter()
        .find(|(name, _, _)| Some(name.as_str()) == drive)
        .map(|(_, used, total)| (*used, *total));
    let cores = first::<u64>(&cpu_count).filter(|n| *n > 0);
    let process_count = mem_props
        .first()
        .and_then(|p| p.get("NumberOfProcesses")?.parse::<u64>().ok());
    let system = mem_props.first().and_then(|p| {
        let caption = p.get("Caption")?;
        let version = p.get("Version").copied().unwrap_or("");
        let text = format!("{caption} {version}");
        let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
        (!text.is_empty()).then(|| clean(&text))
    });
    let uptime = first::<u64>(&uptime).filter(|seconds| *seconds > 0);
    let interfaces: Vec<_> = properties(&net)
        .iter()
        .filter_map(|p| {
            Some((
                resource_name(p.get("Name")?)?,
                p.get("ReceivedBytes")?.parse().ok()?,
                p.get("SentBytes")?.parse().ok()?,
            ))
        })
        .collect();
    let (process_clock, processes, processes_limited) = parse_windows_processes(&process_data)
        .map_or_else(
            || (None, Vec::new(), false),
            |(seconds, rows, limited)| (Some((10_000_000, seconds)), rows, limited),
        );
    Sample {
        cpu,
        memory,
        disk,
        network: network_total(&interfaces, ""),
        uptime,
        cores,
        process_count: process_count.or_else(|| process_clock.map(|_| processes.len() as u64)),
        system,
        mounts,
        interfaces,
        process_clock,
        processes,
        processes_limited,
        ..Sample::default()
    }
}

fn properties(text: &str) -> Vec<HashMap<&str, &str>> {
    let mut records = Vec::new();
    let mut fields = HashMap::new();
    for line in text.lines().chain([""]) {
        if line.trim().is_empty() {
            if !fields.is_empty() {
                records.push(std::mem::take(&mut fields));
            }
        } else if let Some((key, value)) = line.split_once(':') {
            fields.insert(key.trim(), value.trim());
        }
    }
    records
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn service_parsing_distinguishes_loaded_running_and_unloaded_units() {
        let raw = "__OSHELL_UNITS__\nId=alpha.service\nActiveState=active\nSubState=running\nUnitFileState=enabled\nActiveEnterTimestampMonotonic=10000000\n\nId=failed.service\nActiveState=failed\nSubState=failed\nUnitFileState=\nActiveEnterTimestampMonotonic=0\n\nId=oneshot.service\nActiveState=active\nSubState=exited\nUnitFileState=static\nActiveEnterTimestampMonotonic=20000000\n__OSHELL_FILES__\nalpha.service enabled enabled\nfailed.service disabled enabled\nbeta.service masked enabled\n__OSHELL_UPTIME__\n100.2 1000\n";
        let services = parse_systemd_services(raw).unwrap();
        assert_eq!(services.len(), 4);
        let get = |n: &str| services.iter().find(|s| s.name == n).unwrap();
        assert_eq!(get("alpha.service").state, ServiceState::Running);
        assert_eq!(get("alpha.service").uptime, Some(90));
        assert_eq!(get("failed.service").state, ServiceState::Failed);
        assert_eq!(
            get("failed.service").start_mode.as_deref(),
            Some("disabled")
        );
        assert_eq!(get("failed.service").uptime, None);
        assert_eq!(get("beta.service").state, ServiceState::Unloaded);
        assert_eq!(get("oneshot.service").state, ServiceState::Active);
        assert_eq!(get("oneshot.service").uptime, Some(80));
        assert!(parse_systemd_services("not available").is_none());
    }

    #[test]
    fn windows_and_macos_service_status_does_not_invent_runtime() {
        let win = parse_windows_services(
            "Name : Example\nDisplayName : Example service\nState : Running\nStartMode : Auto\n\nName : Stopped\nState : Stopped\nStartMode : Manual\n",
        );
        assert_eq!(win.len(), 2);
        assert_eq!(win[0].state, ServiceState::Running);
        assert_eq!(win[0].display_name.as_deref(), Some("Example service"));
        assert_eq!(win[0].start_mode.as_deref(), Some("Auto"));
        assert_eq!(win[0].uptime, None);
        assert_eq!(win[1].state, ServiceState::Stopped);
        let mac = parse_macos_services(
            "PID\tStatus\tLabel\n345\t0\tcom.example.active\n-\t0\tcom.example.idle\n-\t12\tcom.example.failed\n",
        );
        assert_eq!(
            mac.iter().map(|s| s.state).collect::<Vec<_>>(),
            vec![
                ServiceState::Running,
                ServiceState::Stopped,
                ServiceState::Failed
            ]
        );
        assert!(
            mac.iter()
                .all(|s| s.start_mode.is_none() && s.uptime.is_none())
        );
    }

    #[test]
    fn windows_unicode_and_process_samples_keep_identity_and_units() {
        use base64::Engine as _;
        let query = "Write-Output '中文网卡'";
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(encoded_powershell(query))
            .unwrap();
        let script = String::from_utf16(
            &bytes
                .chunks_exact(2)
                .map(|b| u16::from_le_bytes([b[0], b[1]]))
                .collect::<Vec<_>>(),
        )
        .unwrap();
        assert!(script.contains("[System.Text.UTF8Encoding]::new($false)"));
        assert!(script.contains("Out-String -Width 4096"));
        assert!(script.contains(query));

        let services = parse_windows_services(
            "Name : Example\r\nDisplayName : 中文服务\r\nState : Running\r\n",
        );
        assert_eq!(services[0].display_name.as_deref(), Some("中文服务"));
        assert_eq!(
            properties("Name : 以太网\r\nReceivedBytes : 20")[0]["Name"],
            "以太网"
        );
        let (clock, processes, limited) = parse_windows_processes(
            r#"{"clock":42.25,"processes":[{"pid":123,"start":639000000000000000,"ticks":12500000,"memory":4096,"name":"中文进程.exe"},{"pid":0,"start":1,"ticks":1,"memory":1,"name":"Idle"}]}"#
        ).unwrap();
        assert_eq!(clock, 42.25);
        assert!(!limited);
        assert_eq!(processes.len(), 1);
        assert_eq!(
            (
                processes[0].pid,
                processes[0].start,
                processes[0].ticks,
                processes[0].memory
            ),
            (123, 639000000000000000, 12500000, 4096)
        );
        assert_eq!(processes[0].name, "中文进程.exe");
        assert!(parse_windows_processes("unavailable").is_none());
    }

    #[cfg(windows)]
    #[test]
    fn local_windows_collects_live_unicode_and_process_details() {
        let target = Target::Local;
        assert_eq!(
            target.powershell("Write-Output '中文网卡'").unwrap().trim(),
            "中文网卡"
        );
        let s = sample(&target).unwrap();
        assert!(
            s.system
                .as_deref()
                .is_some_and(|n| n.contains("Windows") && !n.contains('\u{fffd}'))
        );
        assert!(!s.interfaces.is_empty());
        assert!(s.interfaces.iter().all(|i| !i.0.contains('\u{fffd}')));
        assert!(s.process_count.is_some_and(|n| n > 0));
        assert!(s.process_clock.is_some_and(|(hz, _)| hz == 10_000_000));
        let process = s
            .processes
            .iter()
            .find(|p| p.pid == std::process::id())
            .expect("current process");
        assert!(process.memory > 0);
        assert!(windows_process_details(&target, process.pid, process.start).is_some());
        assert!(windows_process_details(&target, process.pid, process.start + 1).is_none());
        let services = services(&target).unwrap().services;
        assert!(!services.is_empty());
        assert!(services.iter().all(|s| {
            !s.name.contains('\u{fffd}')
                && s.display_name
                    .as_deref()
                    .is_none_or(|n| !n.contains('\u{fffd}'))
        }));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn local_linux_collects_live_details_without_a_shell() {
        let s = sample(&Target::Local).unwrap();
        assert!(s.cpu.is_some() && s.cpu_parts.is_some());
        assert!(s.memory.is_some() && s.memory_parts.is_some());
        assert!(s.disk.is_some());
        assert!(s.mounts.iter().any(|m| m.0 == "/"));
        assert!(s.interfaces.iter().any(|i| i.0 == "lo"));
        assert!(s.processes.iter().any(|p| p.pid == std::process::id()));
        assert!(s.process_clock.is_some());
        assert!(s.process_count.is_some_and(|n| n > 0));
    }

    #[test]
    fn monitor_counts_and_remote_clock_keep_unknown_distinct_from_zero() {
        assert_eq!(
            mac_process_count("Processes: 241 total, 2 running\nProcesses: 243 total, 3 running"),
            Some(243)
        );
        assert_eq!(mac_process_count("permission denied"), None);
        assert_eq!(target_uptime(Some(100), "160"), Some(60));
        assert_eq!(target_uptime(Some(100), "99"), None);
        assert_eq!(target_uptime(Some(100), ""), None);
        assert!(windows_system_drive("SystemDrive : C:"));
        assert!(!windows_system_drive("18"));
        let root = parse_linux("", "permission denied", "/dev/sda1 100 60 40 60% /", "", "");
        assert_eq!(root.mounts, vec![("/".to_owned(), 61440, 102400)]);
        assert_eq!(root.disk, Some((61440, 102400)));
        assert_eq!(parse_linux("invalid", "", "", "", "").process_count, None);
        assert_eq!(
            properties("NumberOfProcesses : 0")[0]["NumberOfProcesses"],
            "0"
        );
    }

    #[test]
    fn handles_spaces_parentheses_and_missing_fields() {
        let p = process(
            "42 (worker (main)) S 0 0 0 0 0 0 0 0 0 0 9 12 0 0 0 0 0 0 100 0 4",
            4096,
        )
        .unwrap();
        assert_eq!(
            (p.pid, p.name.as_str(), p.ticks, p.start, p.memory),
            (42, "worker (main)", 21, 100, 16384)
        );
        assert_eq!(
            disks("sda1 100 60 40 60% /volumes/My Volume"),
            vec![("/volumes/My Volume".into(), 61440, 102400)]
        );
        assert_eq!(
            properties("\r\nName : Ethernet: physical\r\nReceivedBytes : 20\r\n\r\n")[0]["Name"],
            "Ethernet: physical"
        );
        assert!(parse_linux("invalid", "", "", "", "").cpu.is_none());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn static_hardware_query_reads_real_local_kernel_cpu_ram_and_disk() {
        let result = host_hardware(&Target::Local, crate::system::ssh::HostSystem::local());
        assert!(
            result
                .kernel
                .as_deref()
                .is_some_and(|s| s.contains("Linux"))
        );
        assert!(result.logical_cores.is_some_and(|n| n > 0));
        assert!(result.memory_bytes.is_some_and(|n| n > 0));
        assert!(result.disk_bytes.is_some_and(|n| n > 0));
    }

    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "requires an already-authenticated loopback SSH ControlMaster"]
    fn loopback_ssh_collects_through_the_live_shared_connection() {
        let socket = std::env::var_os("OSHELL_TEST_SSH_SOCKET")
            .expect("test socket")
            .into();
        let port = std::env::var("OSHELL_TEST_SSH_PORT")
            .expect("test port")
            .parse()
            .unwrap();
        let target = Target::Remote {
            socket,
            endpoint: crate::system::ssh::Endpoint {
                address: "127.0.0.1".into(),
                port,
                user: "oshell-test".into(),
                auth: crate::system::ssh::Auth::Default,
                key_path: String::new(),
            },
        };
        let result = sample(&target).unwrap();
        assert!(result.cpu_parts.is_some() && result.memory_parts.is_some());
        assert!(result.mounts.iter().any(|m| m.0 == "/"));
        assert!(result.interfaces.iter().any(|i| i.0 == "lo"));
        assert!(!result.processes.is_empty());
    }
}

#[cfg(test)]
#[test]
fn resource_actions_treat_names_as_data_not_commands() {
    assert!(!safe_unix_name("-bad"));
    assert!(!safe_unix_name("x;echo unsafe"));
    assert!(!safe_unix_name("a*"));
    assert!(safe_unix_name("foo@bar.service"));
    assert!(safe_unix_name(r"foo\\x2dbar.service"));
    let input = MonitorResource::Interface("Ethernet ' test".into());
    let script = powershell_resource_script(&input, ResourceAction::Details).unwrap();
    assert!(script.contains("Name -ceq 'Ethernet '' test'"));
    assert!(script.contains("Count -ne 1"));
    assert!(powershell_resource_script(&input, ResourceAction::Restart).is_none());
}
