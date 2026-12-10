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

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Sample {
    pub cpu: Option<Cpu>,
    pub memory: Option<(u64, u64)>,
    pub disk: Option<(u64, u64)>,
    pub network: Option<(u64, u64)>,
}

#[derive(Debug, Clone, Copy)]
pub(crate) enum Cpu {
    Ticks { busy: u64, total: u64 },
    Percent(f32),
}

// The same fixed, read-only Linux sampler runs locally or over an existing SSH channel.
const LINUX: &str = r#"
export LC_ALL=C
test -r /proc/stat && test -r /proc/meminfo || exit 2
awk '/^cpu / { total=0; for (i=2;i<=9 && i<=NF;i++) total+=$i; printf "cpu %.0f %.0f\n", total-$5-$6, total; exit }' /proc/stat
awk '/^MemTotal:/ { t=$2 } /^MemAvailable:/ { a=$2; have=1 } END { if(t>0 && have) printf "mem %.0f %.0f\n", (t-a)*1024,t*1024 }' /proc/meminfo
df -Pk / | awk 'NR==2 && $2>0 { printf "disk %.0f %.0f\n",$3*1024,$2*1024 }'
awk -F: 'NR>2 && $1 !~ /^[[:space:]]*lo[[:space:]]*$/ { sub(/^[[:space:]]+/, "", $2); split($2,a,/[[:space:]]+/); if (length(a)>=16) {r+=a[1]; s+=a[9]; seen=1} } END {if(seen) printf "net %.0f %.0f\n",r,s}' /proc/net/dev
"#;

#[cfg(target_os = "macos")]
const MAC: &str = r#"
export LC_ALL=C
top -l 2 -s 1 -n 0 | awk '/^CPU usage:/ { sub(/%/,"",$7); idle=$7; seen=1 } END {if(seen) printf "pct %.2f\n",100-idle}'
total=$(sysctl -n hw.memsize)
vm_stat | awk -v total="$total" '/page size of/ {for(i=1;i<=NF;i++) if($i=="of") p=$(i+1)} /^Pages free:/ {f=$3+0} /^Pages inactive:/ {n=$3+0} /^Pages speculative:/ {s=$3+0} END {if(total>0 && p>0) printf "mem %.0f %.0f\n",total-(f+n+s)*p,total}'
df -Pk / | awk 'NR==2 && $2>0 { printf "disk %.0f %.0f\n",$3*1024,$2*1024 }'
netstat -ibn | awk '$3 ~ /^<Link#/ && $1 != "lo0" && $7 ~ /^[0-9]+$/ && $10 ~ /^[0-9]+$/ {r+=$7;s+=$10; seen=1} END {if(seen) printf "net %.0f %.0f\n",r,s}'
"#;

#[cfg(windows)]
const WINDOWS: &str = r#"
$ErrorActionPreference = 'SilentlyContinue'
$cpu = Get-CimInstance Win32_PerfFormattedData_PerfOS_Processor -Filter "Name='_Total'"
if ($null -ne $cpu.PercentProcessorTime) { 'pct {0}' -f $cpu.PercentProcessorTime }
$os = Get-CimInstance Win32_OperatingSystem
if ($os.TotalVisibleMemorySize -gt 0) { 'mem {0} {1}' -f (([uint64]$os.TotalVisibleMemorySize - [uint64]$os.FreePhysicalMemory)*1024),([uint64]$os.TotalVisibleMemorySize*1024) }
$disk = Get-CimInstance Win32_LogicalDisk -Filter ("DeviceID='" + $env:SystemDrive + "'")
if ($disk.Size -gt 0 -and $null -ne $disk.FreeSpace) { 'disk {0} {1}' -f ($disk.Size - $disk.FreeSpace),$disk.Size }
$links = @(Get-NetAdapterStatistics)
if ($links.Count -gt 0) { $r=[uint64]0; $s=[uint64]0; foreach($link in $links) { $r += [uint64]$link.ReceivedBytes; $s += [uint64]$link.SentBytes }; 'net {0} {1}' -f $r,$s }
"#;

pub(crate) fn collect(target: Target) -> Result<Sample, String> {
    let (command, remote) = match target {
        Target::Local => (local_command()?, false),
        Target::Remote { socket, endpoint } => {
            if !socket.exists() {
                return Err("当前 SSH 会话没有可用的共享通道".into());
            }
            let mut command = Command::new("ssh");
            // No new network connection or credential prompts if the master disappears.
            command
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
                .arg(socket)
                .args(["-p", &endpoint.port.to_string()]);
            if !endpoint.user.is_empty() {
                command.args(["-l", &endpoint.user]);
            }
            let script = format!("sh -c '{}'", LINUX.replace(char::from(39), "'\\''"));
            command.args(["--", &endpoint.address]).arg(script);
            (command, true)
        }
    };
    let output = run(command)?;
    parse(&output).ok_or_else(|| {
        if remote {
            "远端未提供 Linux 监控数据"
        } else {
            "未读取到本机监控数据"
        }
        .into()
    })
}

fn local_command() -> Result<Command, String> {
    #[cfg(target_os = "linux")]
    {
        let mut c = Command::new("sh");
        c.args(["-c", LINUX]);
        Ok(c)
    }
    #[cfg(target_os = "macos")]
    {
        let mut c = Command::new("sh");
        c.args(["-c", MAC]);
        Ok(c)
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let mut c = Command::new("powershell.exe");
        c.args(["-NoProfile", "-NonInteractive", "-Command", WINDOWS])
            .creation_flags(0x08000000);
        Ok(c)
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    {
        Err("当前系统暂不支持本机监控".into())
    }
}

fn run(mut command: Command) -> Result<String, String> {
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
    if !status.success() {
        return Err("无法采集指标：设备不支持或 SSH 共享通道已断开".into());
    }
    output.rewind().map_err(|_| "无法读取采样数据")?;
    let mut text = String::new();
    output
        .take(4096)
        .read_to_string(&mut text)
        .map_err(|_| "无法读取采样数据")?;
    Ok(text)
}

fn parse(output: &str) -> Option<Sample> {
    let mut sample = Sample::default();
    for line in output.lines() {
        let mut fields = line.split_whitespace();
        let key = fields.next();
        if key == Some("pct") {
            if let Some(p) = fields.next().and_then(|v| v.parse::<f32>().ok())
                && (0.0..=100.0).contains(&p)
            {
                sample.cpu = Some(Cpu::Percent(p));
            }
            continue;
        }
        let (Some(a), Some(b)) = (
            fields.next().and_then(|v| v.parse::<u64>().ok()),
            fields.next().and_then(|v| v.parse::<u64>().ok()),
        ) else {
            continue;
        };
        match key {
            Some("cpu") if a <= b && b > 0 => sample.cpu = Some(Cpu::Ticks { busy: a, total: b }),
            Some("mem") if a <= b && b > 0 => sample.memory = Some((a, b)),
            Some("disk") if a <= b && b > 0 => sample.disk = Some((a, b)),
            Some("net") => sample.network = Some((a, b)),
            _ => {}
        }
    }
    (sample.cpu.is_some()
        || sample.memory.is_some()
        || sample.disk.is_some()
        || sample.network.is_some())
    .then_some(sample)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_metrics_without_inventing_missing_values() {
        let sample =
            parse("Welcome\ncpu 500 2000\nmem 1024 4096\ndisk 500 0\nnet 100 300\n").unwrap();
        assert!(matches!(
            sample.cpu,
            Some(Cpu::Ticks {
                busy: 500,
                total: 2000
            })
        ));
        assert_eq!(sample.memory, Some((1024, 4096)));
        assert_eq!(sample.disk, None);
        assert_eq!(sample.network, Some((100, 300)));
        assert!(parse("nothing useful\npct NaN").is_none());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn collects_real_linux_local_metrics() {
        let sample = collect(Target::Local).unwrap();
        assert!(sample.cpu.is_some());
        assert!(sample.memory.is_some());
        assert!(sample.disk.is_some());
    }
}
