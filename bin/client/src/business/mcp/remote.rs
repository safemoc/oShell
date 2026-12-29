//! Authorized MCP operations. Never run a local shell or retry authentication.
use crate::system::terminal::metrics::Target;
use std::{process::Stdio, time::Duration};
use tokio::{
    io::{AsyncRead, AsyncReadExt},
    process::Command,
};

const MAX_OUTPUT: usize = 64 * 1024;
const COMMAND_TIMEOUT: Duration = Duration::from_secs(300);

pub(super) fn ssh_command(target: Target, command: &str) -> Result<Command, String> {
    let Target::Remote { socket, endpoint } = target else {
        return Err("只允许使用已认证的远程 SSH 共享通道".into());
    };
    if !socket.exists() {
        return Err("SSH 共享通道已关闭，请先连接".into());
    }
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
        .arg(socket)
        .args(["-p", &endpoint.port.to_string()]);
    if !endpoint.user.is_empty() {
        process.args(["-l", &endpoint.user]);
    }
    // The saved endpoint is the target, while the supplied command is exactly one
    // SSH argv value. It is evaluated by the intended remote shell only.
    process.args(["--", &endpoint.address]).arg(command);
    #[cfg(windows)]
    process.creation_flags(0x08000000);
    Ok(process)
}

async fn capture(mut stream: impl AsyncRead + Unpin) -> std::io::Result<String> {
    let mut bytes = Vec::new();
    let mut truncated = false;
    let mut chunk = [0; 8192];
    loop {
        let count = stream.read(&mut chunk).await?;
        if count == 0 {
            break;
        }
        let remaining = MAX_OUTPUT.saturating_sub(bytes.len());
        bytes.extend_from_slice(&chunk[..count.min(remaining)]);
        truncated |= count > remaining;
    }
    let mut output: String = String::from_utf8_lossy(&bytes)
        .chars()
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
        .collect();
    if truncated {
        output.push_str("\n[输出已截断]");
    }
    Ok(output)
}

pub(crate) async fn execute(target: Target, command: String) -> Result<String, String> {
    let mut child = ssh_command(target, &command)?
        .kill_on_drop(true)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|_| "无法启动已认证 SSH 通道".to_owned())?;
    let stdout = child.stdout.take().ok_or("无法读取命令输出")?;
    let stderr = child.stderr.take().ok_or("无法读取命令错误输出")?;
    let result = tokio::time::timeout(COMMAND_TIMEOUT, async {
        tokio::try_join!(child.wait(), capture(stdout), capture(stderr))
    })
    .await;
    let (status, stdout, stderr) = match result {
        Ok(Ok(value)) => value,
        Ok(Err(_)) => {
            let _ = child.kill().await;
            return Err("读取远程命令结果失败".into());
        }
        Err(_) => {
            let _ = child.kill().await;
            return Err(
                "远程命令超时，SSH 本地通道已关闭；不能保证远端命令已停止，请核对远端状态".into(),
            );
        }
    };
    let summary = format!(
        "exit_code: {}\nstdout:\n{stdout}\nstderr:\n{stderr}",
        status
            .code()
            .map_or_else(|| "unknown".into(), |code| code.to_string())
    );
    if status.success() {
        Ok(summary)
    } else {
        Err(summary)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn local_shell_is_never_available() {
        assert!(ssh_command(Target::Local, "echo ignored").is_err());
    }

    #[test]
    fn ssh_invocation_has_no_local_shell_or_fallback_connection() {
        use crate::system::ssh::{Auth, Endpoint};
        let socket = tempfile::NamedTempFile::new().unwrap();
        let command = "docker compose up -d; docker ps";
        let process = ssh_command(
            Target::Remote {
                socket: socket.path().to_owned(),
                endpoint: Endpoint {
                    address: "fixture.invalid".into(),
                    port: 2222,
                    user: "deploy".into(),
                    auth: Auth::Default,
                    key_path: "not-read".into(),
                },
            },
            command,
        )
        .unwrap();
        let raw = process.as_std();
        let args: Vec<_> = raw.get_args().map(|v| v.to_string_lossy()).collect();
        assert_eq!(raw.get_program(), "ssh");
        assert!(args.iter().any(|v| v == "ProxyCommand=false"));
        assert!(args.iter().any(|v| v == "BatchMode=yes"));
        assert!(args.iter().any(|v| v == "ControlMaster=no"));
        assert_eq!(args.last().unwrap(), command);
        assert!(!args.iter().any(|v| v == "not-read"));
    }
}
