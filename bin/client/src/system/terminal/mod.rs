pub(crate) mod directory;
pub(crate) mod metrics;

use std::{
    collections::HashMap,
    env,
    io::{self, Write},
    path::Path,
};

use iced_term::{
    ColorPalette, Terminal,
    settings::{BackendSettings, FontSettings, Settings, ThemeSettings},
};

use crate::config;

pub(crate) struct ShellHook {
    _startup: Option<tempfile::NamedTempFile>,
    pub(crate) marker: String,
    pub(crate) tracks_input: bool,
}

pub(crate) fn session_hook(marker: String) -> ShellHook {
    ShellHook {
        _startup: None,
        tracks_input: false,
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
        },
    ))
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
            let prompt = env::var("PROMPT").unwrap_or_else(|_| "$P$G".into());
            environment.insert(
                "PROMPT".into(),
                format!("$E]2;{marker}:cwd:win:$P:end$E\\{prompt}"),
            );
            (Vec::new(), Some(session_hook(marker)))
        } else if let Some(args) = directory::local_args(shell, &marker) {
            (args, Some(session_hook(marker)))
        } else {
            (Vec::new(), None)
        }
    };
    open(id, program, args, environment).map(|terminal| (terminal, hook))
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
            background: "#f4f6f9".into(),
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
