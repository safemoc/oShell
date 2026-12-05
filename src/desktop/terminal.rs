use std::{collections::HashMap, env, fs, io};

use iced_term::{
    ColorPalette, Terminal,
    settings::{BackendSettings, Settings, ThemeSettings},
};
use tempfile::{Builder, TempPath};

use super::askpass::{Bridge, Prompt};
use crate::hosts::{Auth, ConnectionResult, Request};

pub(super) fn open_local(id: u64) -> io::Result<Terminal> {
    let (shell_variable, fallback_shell) = if cfg!(windows) {
        ("ComSpec", "cmd.exe")
    } else {
        ("SHELL", "/bin/sh")
    };
    let program = env::var(shell_variable)
        .ok()
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| fallback_shell.to_owned());

    open(id, program, Vec::new(), HashMap::new())
}

pub(super) struct SshSession {
    pub(super) request: Box<Request>,
    trace: TempPath,
    bridge: Option<Bridge>,
    pub(super) pending: bool,
}

impl SshSession {
    pub(super) fn open(
        id: u64,
        mut request: Box<Request>,
    ) -> Result<(Terminal, Self), (Box<Request>, io::Error)> {
        let result = (|| {
            let trace = Builder::new()
                .prefix("oshell-ssh-")
                .tempfile()?
                .into_temp_path();
            let bridge =
                Bridge::start(trace.to_path_buf(), std::mem::take(&mut request.credential))?;
            let endpoint = &request.endpoint;
            let mut args = vec![
                "-v".into(),
                "-o".into(),
                "ConnectTimeout=10".into(),
                "-o".into(),
                "BatchMode=no".into(),
                "-o".into(),
                "StrictHostKeyChecking=ask".into(),
                "-o".into(),
                "FingerprintHash=sha256".into(),
                "-S".into(),
                "none".into(),
                "-E".into(),
                trace.to_string_lossy().into_owned(),
                "-p".into(),
                endpoint.port.to_string(),
            ];
            if !endpoint.user.is_empty() {
                args.extend(["-l".into(), endpoint.user.clone()]);
            }
            match endpoint.auth {
                Auth::Default => {}
                Auth::Password => args.extend([
                    "-o".into(),
                    "PreferredAuthentications=password,keyboard-interactive".into(),
                ]),
                Auth::Agent => args.extend([
                    "-o".into(),
                    "PreferredAuthentications=publickey".into(),
                    "-o".into(),
                    "IdentityFile=none".into(),
                    "-o".into(),
                    "IdentitiesOnly=no".into(),
                ]),
                Auth::IdentityFile => args.extend([
                    "-o".into(),
                    "PreferredAuthentications=publickey".into(),
                    "-o".into(),
                    "IdentitiesOnly=yes".into(),
                    "-i".into(),
                    endpoint.key_path.clone(),
                ]),
            }
            args.extend([
                if request.test { "-T" } else { "-t" }.into(),
                "--".into(),
                endpoint.address.clone(),
            ]);
            if request.test {
                args.push("exit".into());
            }
            let terminal = open(id, "ssh".into(), args, bridge.environment()?)?;
            Ok((terminal, trace, bridge))
        })();
        match result {
            Ok((terminal, trace, bridge)) => Ok((
                terminal,
                Self {
                    request,
                    trace,
                    bridge: Some(bridge),
                    pending: true,
                },
            )),
            Err(error) => Err((request, error)),
        }
    }

    pub(super) fn next_prompt(&self) -> Option<Prompt> {
        self.bridge.as_ref()?.next_prompt()
    }

    pub(super) fn observe(&mut self, ended: bool, cancelled: bool) -> Option<ConnectionResult> {
        if !self.pending {
            return None;
        }
        let log = fs::read(&self.trace).unwrap_or_default();
        let log = String::from_utf8_lossy(&log);
        let authenticated = log.lines().any(authenticated_line);
        let result = if authenticated {
            ConnectionResult::Connected
        } else if cancelled {
            ConnectionResult::Cancelled
        } else if ended {
            let detail: String = log
                .lines()
                .rev()
                .find(|line| !line.trim().is_empty() && !line.starts_with("debug1:"))
                .unwrap_or_default()
                .chars()
                .filter(|c| !c.is_control())
                .take(220)
                .collect();
            let error = if log.contains("REMOTE HOST IDENTIFICATION HAS CHANGED") {
                "SSH 主机指纹发生变化。请先核对服务器的新指纹。".to_owned()
            } else if detail.is_empty() {
                "SSH 连接失败。请检查系统 OpenSSH 和连接配置。".to_owned()
            } else {
                format!("SSH 连接失败。{detail}")
            };
            ConnectionResult::Failed(error)
        } else {
            return None;
        };
        self.pending = false;
        self.bridge = None;
        Some(result)
    }
}

fn authenticated_line(line: &str) -> bool {
    // Both messages are emitted only after SSH2_MSG_USERAUTH_SUCCESS.
    (line.starts_with("Authenticated to ") && line.contains(" using \"") && line.ends_with("\"."))
        || (line.starts_with("debug1: Authentication succeeded (") && line.ends_with(")."))
}

fn open(
    id: u64,
    program: String,
    args: Vec<String>,
    mut environment: HashMap<String, String>,
) -> io::Result<Terminal> {
    environment.extend([
        ("TERM".into(), "xterm-256color".into()),
        ("COLORTERM".into(), "truecolor".into()),
    ]);
    Terminal::new(
        id,
        Settings {
            backend: BackendSettings {
                program,
                working_directory: env::home_dir(),
                env: environment,
                args,
            },
            theme: ThemeSettings::new(Box::new(color_palette(false))),
            ..Settings::default()
        },
    )
}

pub(super) fn color_palette(light: bool) -> ColorPalette {
    if light {
        ColorPalette {
            background: "#ffffff".into(),
            foreground: "#24272e".into(),
            black: "#24272e".into(),
            red: "#a82a35".into(),
            green: "#217a46".into(),
            yellow: "#875509".into(),
            blue: "#2459b4".into(),
            magenta: "#833b95".into(),
            cyan: "#1b6876".into(),
            white: "#56606e".into(),
            bright_black: "#5d6572".into(),
            bright_red: "#b93645".into(),
            bright_green: "#27794d".into(),
            bright_yellow: "#8a5d16".into(),
            bright_blue: "#2c66c6".into(),
            bright_magenta: "#8b42a3".into(),
            bright_cyan: "#1e7282".into(),
            bright_white: "#3c4450".into(),
            ..ColorPalette::default()
        }
    } else {
        ColorPalette {
            background: "#1e1f22".into(),
            foreground: "#eceef2".into(),
            ..ColorPalette::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::authenticated_line;

    #[test]
    fn recognizes_authentication_success_from_openssh_8_and_9() {
        assert!(authenticated_line(
            "debug1: Authentication succeeded (publickey)."
        ));
        assert!(authenticated_line(
            "Authenticated to localhost ([::1]:22) using \"publickey\"."
        ));
        assert!(!authenticated_line("debug1: Server accepts key: /tmp/key"));
        assert!(!authenticated_line(
            "debug1: Remote: Authentication succeeded (publickey)."
        ));
    }
}
