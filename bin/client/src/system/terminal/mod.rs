pub(crate) mod metrics;

use std::{collections::HashMap, env, io};

use iced_term::{
    ColorPalette, Terminal,
    settings::{BackendSettings, FontSettings, Settings, ThemeSettings},
};

use crate::config;

pub(crate) fn open_local(id: u64) -> io::Result<Terminal> {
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

pub(super) fn open(
    id: u64,
    program: String,
    args: Vec<String>,
    mut environment: HashMap<String, String>,
) -> io::Result<Terminal> {
    environment.extend([
        ("TERM".into(), "xterm-256color".into()),
        ("COLORTERM".into(), "truecolor".into()),
    ]);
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
