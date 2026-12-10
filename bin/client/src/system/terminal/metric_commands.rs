use super::{Cpu, Process, Sample, Target, run};
use std::{collections::HashMap, process::Command, thread};

#[derive(Clone, Copy)]
enum Os {
    Linux,
    Mac,
    Windows,
}

impl Target {
    fn call(&self, program: &str, args: &[&str], partial: bool) -> Option<String> {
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
                // Only fixed probes below become command arguments. No input from the terminal is
                // used. The only glob is the fixed process-stat path on Linux.
                let invocation = if program == "powershell.exe" {
                    format!(
                        "powershell.exe -NoProfile -NonInteractive -Command \"{}\"",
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
                windows
                    .lines()
                    .any(|l| l.trim() == "18")
                    .then_some(Os::Windows)
            }
        }
    }

    fn powershell(&self, command: &str) -> Option<String> {
        self.call(
            "powershell.exe",
            &["-NoProfile", "-NonInteractive", "-Command", command],
            false,
        )
    }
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

fn gather<const N: usize>(jobs: [impl FnOnce() -> Option<String> + Send; N]) -> [String; N] {
    thread::scope(|scope| {
        jobs.map(|f| scope.spawn(f))
            .map(|h| h.join().ok().flatten().unwrap_or_default())
    })
}

fn linux(target: &Target) -> Sample {
    #[allow(clippy::type_complexity)]
    let commands: [(&str, &[&str]); 5] = [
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
    ];
    let [system, mounts, root, config, processes] = gather(commands.map(|(program, args)| {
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
                target.call(program, args, program == "cat")
            }
        }
    }));
    parse_linux(&system, &mounts, &root, &config, &processes)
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
    sample.disk = disks(root)
        .into_iter()
        .next()
        .map(|(_, used, total)| (used, total));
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
    if let Some(page) = config_field("PAGESIZE").or_else(|| config_field("PAGE_SIZE")) {
        let mut rows = processes.lines().filter_map(|line| process(line, page));
        sample.processes.extend(rows.by_ref().take(5000));
        sample.processes_limited = rows.next().is_some();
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

fn mac(target: &Target) -> Sample {
    let cmds: [(&str, &[&str]); 5] = [
        ("top", &["-l", "2", "-s", "1", "-n", "0"]),
        ("sysctl", &["-n", "hw.memsize"]),
        ("vm_stat", &[]),
        ("df", &["-klP"]),
        ("netstat", &["-ibn"]),
    ];
    let [top, ram, vm, disk, net] = gather(cmds.map(|(p, a)| move || target.call(p, a, false)));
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
    let memory = first::<u64>(&ram).and_then(|total| {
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
    Sample {
        cpu,
        memory,
        disk,
        network: network_total(&interfaces, "lo0"),
        interfaces,
        mounts,
        ..Sample::default()
    }
}

fn windows(target: &Target) -> Sample {
    let queries = [
        "Get-CimInstance Win32_PerfFormattedData_PerfOS_Processor | Where-Object Name -eq '_Total' | Format-List PercentProcessorTime",
        "Get-CimInstance Win32_OperatingSystem | Format-List TotalVisibleMemorySize,FreePhysicalMemory,SystemDrive",
        "Get-CimInstance Win32_LogicalDisk -Filter 'DriveType=3' | Format-List DeviceID,Size,FreeSpace",
        "Get-NetAdapterStatistics | Format-List Name,ReceivedBytes,SentBytes",
    ];
    let [cpu, mem, volumes, net] = gather(queries.map(|q| move || target.powershell(q)));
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
    let interfaces: Vec<_> = properties(&net)
        .iter()
        .filter_map(|p| {
            Some((
                clean(p.get("Name")?),
                p.get("ReceivedBytes")?.parse().ok()?,
                p.get("SentBytes")?.parse().ok()?,
            ))
        })
        .collect();
    Sample {
        cpu,
        memory,
        disk,
        network: network_total(&interfaces, ""),
        mounts,
        interfaces,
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
