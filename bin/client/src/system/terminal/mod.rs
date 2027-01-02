pub(crate) mod directory;
pub(crate) mod metrics;

use std::{
    collections::HashMap,
    env,
    io::{self, Write},
    path::Path,
};

use iced_term::{
    ColorPalette, STOCK_CMD_PATH_SGR, Terminal,
    settings::{BackendSettings, FontSettings, Settings, ThemeSettings},
};

use crate::config;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CompletionShell {
    Bash,
    Cmd,
    PowerShell,
    Unknown,
}
impl CompletionShell {
    pub(crate) fn native_windows(self) -> bool {
        matches!(self, Self::Cmd | Self::PowerShell)
    }
}

pub(crate) struct ShellHook {
    pub(crate) completion_shell: CompletionShell,
    _startup: Option<tempfile::NamedTempFile>,
    pub(crate) marker: String,
    pub(crate) tracks_input: bool,
}

pub(crate) fn session_hook(marker: String) -> ShellHook {
    ShellHook {
        _startup: None,
        tracks_input: false,
        completion_shell: CompletionShell::Unknown,
        marker,
    }
}

fn bash_prompt() -> io::Result<(Vec<String>, ShellHook)> {
    let mut startup = tempfile::NamedTempFile::new_in(super::temporary_directory())?;
    let marker = format!("oshell-prompt-{}", uuid::Uuid::new_v4());
    writeln!(startup, "[[ ! -r ~/.bashrc ]] || source ~/.bashrc")?;
    startup.write_all(directory::bash(&marker).as_bytes())?;
    startup.flush()?;
    let args = vec![
        "--rcfile".into(),
        startup.path().to_string_lossy().into_owned(),
    ];
    Ok((
        args,
        ShellHook {
            _startup: Some(startup),
            marker,
            tracks_input: true,
            completion_shell: CompletionShell::Bash,
        },
    ))
}

// CMD's stock prompt doesn't emit ANSI color. Preserve customized PROMPT
// values and leave the invisible directory report outside visible color SGR.
// This is the application's own UI prompt, not third-party NO_COLOR output.
fn is_stock_cmd_prompt(custom: Option<&str>) -> bool {
    custom.is_none_or(|prompt| prompt.eq_ignore_ascii_case("$P$G"))
}

fn cmd_prompt(marker: &str, custom: Option<&str>) -> String {
    let prompt = if is_stock_cmd_prompt(custom) {
        format!("{STOCK_CMD_PATH_SGR}$P$E[0m$G")
    } else {
        custom.unwrap_or_default().to_owned()
    };
    format!("$E]2;{marker}:cwd:win:$P:end$E\\{prompt}$E]2;{marker}:completion-ready$E\\")
}

pub(crate) fn open_local(id: u64) -> io::Result<(Terminal, Option<ShellHook>)> {
    let (shell_variable, fallback_shell) = if cfg!(windows) {
        ("ComSpec", "cmd.exe")
    } else {
        ("SHELL", "/bin/sh")
    };
    let program = env::var(shell_variable)
        .ok()
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| fallback_shell.to_owned());

    let mut environment = HashMap::new();
    let mut stock_cmd_prompt = false;
    if env::var_os("CLICOLOR").is_none() && env::var_os("NO_COLOR").is_none() {
        environment.insert("CLICOLOR".into(), "1".into());
    }
    let shell = Path::new(&program)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default();
    if !cfg!(windows) {
        environment.insert("SHELL".into(), program.clone());
    }
    let (args, hook) = if shell == "bash" && !cfg!(windows) {
        let (args, hook) = bash_prompt()?;
        (args, Some(hook))
    } else {
        let marker = format!("oshell-prompt-{}", uuid::Uuid::new_v4());
        if cfg!(windows) && shell.eq_ignore_ascii_case("cmd.exe") {
            let prompt = env::var("PROMPT").ok();
            stock_cmd_prompt = is_stock_cmd_prompt(prompt.as_deref());
            environment.insert("PROMPT".into(), cmd_prompt(&marker, prompt.as_deref()));
            let mut hook = session_hook(marker);
            hook.completion_shell = CompletionShell::Cmd;
            (Vec::new(), Some(hook))
        } else if let Some(args) = directory::local_args(shell, &marker) {
            let mut hook = session_hook(marker);
            if matches!(
                shell.to_ascii_lowercase().as_str(),
                "pwsh" | "pwsh.exe" | "powershell" | "powershell.exe"
            ) {
                hook.completion_shell = CompletionShell::PowerShell;
            }
            (args, Some(hook))
        } else {
            (Vec::new(), None)
        }
    };
    open(id, program, args, environment).map(|mut terminal| {
        terminal.set_stock_cmd_prompt(stock_cmd_prompt);
        (terminal, hook)
    })
}

pub(super) fn open(
    id: u64,
    program: String,
    args: Vec<String>,
    mut environment: HashMap<String, String>,
) -> io::Result<Terminal> {
    environment
        .entry("TERM".into())
        .or_insert_with(|| "xterm-256color".into());
    environment
        .entry("COLORTERM".into())
        .or_insert_with(|| "truecolor".into());
    let font = config::typography();
    Terminal::new(
        id,
        Settings {
            font: FontSettings {
                size: font.size,
                scale_factor: font.line_height,
                font_type: font.font(),
            },
            backend: BackendSettings {
                program,
                working_directory: env::home_dir(),
                env: environment,
                args,
            },
            theme: ThemeSettings::new(Box::new(color_palette(false))),
        },
    )
}

pub(crate) fn color_palette(light: bool) -> ColorPalette {
    if light {
        ColorPalette {
            background: "#ffffff".into(),
            foreground: "#27364a".into(),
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
            background: "#1c1d21".into(),
            foreground: "#c2cbd9".into(),
            black: "#343b49".into(),
            red: "#ea8792".into(),
            green: "#6bcc62".into(),
            yellow: "#e2bd82".into(),
            blue: "#5594fa".into(),
            magenta: "#bd9edb".into(),
            cyan: "#88c5d0".into(),
            white: "#d4dcea".into(),
            bright_black: "#8590a2".into(),
            bright_red: "#f29ca8".into(),
            bright_green: "#9cdbb6".into(),
            bright_yellow: "#eed19a".into(),
            bright_blue: "#a2bff3".into(),
            bright_magenta: "#cfb2ec".into(),
            bright_cyan: "#a1d9e2".into(),
            bright_white: "#e4eaf3".into(),
            dim_foreground: "#909db0".into(),
            ..ColorPalette::default()
        }
    }
}

#[cfg(test)]
mod prompt_tests {
    use super::*;

    #[test]
    fn cmd_stock_prompt_colors_path_without_altering_custom_prompts() {
        let prefix = "$E]2;test:cwd:win:$P:end$E\\";
        for value in [None, Some("$p$g")] {
            assert_eq!(
                cmd_prompt("test", value),
                format!("{prefix}{STOCK_CMD_PATH_SGR}$P$E[0m$G$E]2;test:completion-ready$E\\")
            );
        }
        let custom = "$E[32m$T $P$G$E[0m";
        assert_eq!(
            cmd_prompt("test", Some(custom)),
            format!("{prefix}{custom}$E]2;test:completion-ready$E\\")
        );
    }

    #[cfg(windows)]
    #[test]
    fn windows_cmd_emits_colored_path_and_directory_report() {
        use std::process::{Command, Stdio};
        let mut child = Command::new("cmd.exe")
            .args(["/D", "/Q"])
            .env("PROMPT", cmd_prompt("prompt-fixture", None))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(b"echo fixture\r\nexit 0\r\n")
            .unwrap();
        let output = child.wait_with_output().unwrap();
        assert!(output.status.success());
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(stdout.contains("\x1b]2;prompt-fixture:completion-ready\x1b\\"));
        let marker = stdout
            .split("\x1b]2;prompt-fixture:cwd:win:")
            .nth(1)
            .expect("missing directory marker");
        let (path, visible) = marker
            .split_once(":end\x1b\\")
            .expect("missing OSC terminator");
        assert!(
            visible.starts_with(&format!("\x1b[38;2;19;113;211m{path}\x1b[0m>")),
            "unexpected prompt: {visible:?}"
        );
    }
}
