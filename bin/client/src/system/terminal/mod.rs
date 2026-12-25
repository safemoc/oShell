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

pub(crate) struct BashPrompt {
    _startup: Option<tempfile::NamedTempFile>,
    pub(crate) marker: String,
}

pub(crate) fn remote_prompt(marker: String) -> BashPrompt {
    BashPrompt {
        _startup: None,
        marker,
    }
}

fn bash_prompt() -> io::Result<BashPrompt> {
    let mut startup = tempfile::NamedTempFile::new_in(super::temporary_directory())?;
    let marker = format!("oshell-prompt-{}", uuid::Uuid::new_v4());
    writeln!(startup, "[[ ! -r ~/.bashrc ]] || source ~/.bashrc")?;
    writeln!(startup, "if (( BASH_VERSINFO[0] >= 5 )); then")?;
    writeln!(
        startup,
        r"  __oshell_prompt_suffix='\[\e]2;{marker}:ready\a\]'"
    )?;
    writeln!(
        startup,
        "  __oshell_prompt() {{ [[ $PS1 == *\"$__oshell_prompt_suffix\" ]] || PS1+=\"$__oshell_prompt_suffix\"; }}"
    )?;
    writeln!(startup, "  PROMPT_COMMAND+=(__oshell_prompt)")?;
    writeln!(startup, r#"  PS0=$'\e]2;{marker}:busy\a'"${{PS0-}}""#)?;
    writeln!(startup, "fi")?;
    startup.flush()?;
    Ok(BashPrompt {
        _startup: Some(startup),
        marker,
    })
}

pub(crate) fn open_local(id: u64) -> io::Result<(Terminal, Option<BashPrompt>)> {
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
    let hook = (!cfg!(windows)
        && Path::new(&program)
            .file_name()
            .is_some_and(|name| name == "bash"))
    .then(|| bash_prompt().ok())
    .flatten();
    let args = hook.as_ref().map_or_else(Vec::new, |hook| {
        vec![
            "--rcfile".into(),
            hook._startup
                .as_ref()
                .expect("local prompt hook has a startup file")
                .path()
                .to_string_lossy()
                .into_owned(),
        ]
    });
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
