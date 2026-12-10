use std::{
    env,
    error::Error,
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    sync::OnceLock,
};

use serde::{Deserialize, Serialize};
use tempfile::NamedTempFile;

pub(crate) const DEFAULT_LATIN_FAMILY: &str = "JetBrains Mono";
pub(crate) const DEFAULT_CJK_FAMILY: &str = "Noto Sans CJK SC";

#[derive(Default, Deserialize, Serialize)]
#[serde(default)]
struct Config {
    font: Typography,
}

#[derive(Deserialize, Serialize)]
#[serde(default)]
pub(crate) struct Typography {
    family: String,
    cjk_family: String,
    pub(crate) size: f32,
    pub(crate) line_height: f32,
}

impl Default for Typography {
    fn default() -> Self {
        Self {
            family: DEFAULT_LATIN_FAMILY.into(),
            cjk_family: DEFAULT_CJK_FAMILY.into(),
            size: 13.0,
            line_height: 1.2,
        }
    }
}

impl Typography {
    pub(crate) fn font(&'static self) -> iced::Font {
        iced::Font::with_name(self.family.trim())
    }

    pub(crate) fn cjk_family(&self) -> &str {
        let family = self.cjk_family.trim();
        if family.eq_ignore_ascii_case("Microsoft YaHei")
            || family.eq_ignore_ascii_case("Microsoft YaHei UI")
            || matches!(family, "微软雅黑" | "微软雅黑 UI")
        {
            return DEFAULT_CJK_FAMILY;
        }
        family
    }
}

pub(crate) fn typography() -> &'static Typography {
    static CONFIG: OnceLock<Config> = OnceLock::new();
    &CONFIG.get_or_init(load).font
}

pub(crate) fn config_path() -> Option<PathBuf> {
    let base = if cfg!(windows) {
        env::var_os("APPDATA").map(PathBuf::from)
    } else if cfg!(target_os = "macos") {
        env::home_dir().map(|home| home.join("Library/Application Support"))
    } else {
        env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .or_else(|| env::home_dir().map(|home| home.join(".config")))
    };
    base.map(|directory| directory.join("oShell/config.toml"))
}

fn load() -> Config {
    let Some(path) = config_path() else {
        return Config::default();
    };
    read_or_create(&path).unwrap_or_else(|error| {
        eprintln!(
            "无法使用配置文件 {}，已使用默认字体。{error}",
            path.display()
        );
        Config::default()
    })
}

fn read_or_create(path: &Path) -> Result<Config, Box<dyn Error>> {
    match fs::read_to_string(path) {
        Ok(source) => return parse(&source),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }

    let directory = path
        .parent()
        .ok_or_else(|| io::Error::other("找不到配置目录"))?;
    fs::create_dir_all(directory)?;
    let config = Config::default();
    let mut file = NamedTempFile::new_in(directory)?;
    file.write_all(toml::to_string_pretty(&config)?.as_bytes())?;
    match file.persist_noclobber(path) {
        Ok(_) => Ok(config),
        Err(error) if error.error.kind() == io::ErrorKind::AlreadyExists => {
            parse(&fs::read_to_string(path)?)
        }
        Err(error) => Err(error.into()),
    }
}

fn parse(source: &str) -> Result<Config, Box<dyn Error>> {
    let config: Config = toml::from_str(source)?;
    let font = &config.font;
    if font.family.trim().is_empty()
        || font.cjk_family().is_empty()
        || !font.size.is_finite()
        || font.size <= 0.0
        || !font.line_height.is_finite()
        || font.line_height <= 0.0
        || !(font.size * font.line_height).is_finite()
    {
        return Err(io::Error::other("字体名称不能为空，字号和行高须为有限正数").into());
    }
    Ok(config)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn existing_yahei_config_resolves_to_bundled_noto() {
        let config = parse(
            r#"
            [font]
            cjk_family = "Microsoft YaHei"
            size = 15.0
            "#,
        )
        .unwrap();

        assert_eq!(config.font.cjk_family(), DEFAULT_CJK_FAMILY);
        assert_eq!(config.font.size, 15.0);
    }
}
