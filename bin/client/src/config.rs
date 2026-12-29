use std::{
    env,
    error::Error,
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::{OnceLock, RwLock},
};

use serde::{Deserialize, Serialize};
use tempfile::NamedTempFile;

pub(crate) const DEFAULT_LATIN_FAMILY: &str = "JetBrains Mono";
pub(crate) const DEFAULT_CJK_FAMILY: &str = "Noto Sans CJK SC";

#[derive(Default, Deserialize, Serialize)]
#[serde(default)]
struct Config {
    font: Typography,
    appearance: Appearance,
    terminal: TerminalPreferences,
    window: WindowPreferences,
    hosts: HostPreferences,
    renderer: RendererPreferences,
    ui: UiPreferences,
    ai: AiPreferences,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ExecutionVisibility {
    Explicit,
    #[default]
    Implicit,
}

pub(crate) const DEFAULT_AI_BASE_URL: &str = "https://api.openai.com/v1";
pub(crate) const DEFAULT_AI_MODEL: &str = "gpt-4o-mini";

#[derive(Clone, Deserialize, Serialize)]
#[serde(default)]
struct AiPreferences {
    mode: crate::business::ai::Mode,
    execution_visibility: ExecutionVisibility,
    base_url: String,
    model: String,
}

impl Default for AiPreferences {
    fn default() -> Self {
        Self {
            mode: Default::default(),
            execution_visibility: Default::default(),
            base_url: DEFAULT_AI_BASE_URL.into(),
            model: DEFAULT_AI_MODEL.into(),
        }
    }
}

pub(crate) fn ai_connection() -> (&'static str, &'static str) {
    let ai = &startup().ai;
    (&ai.base_url, &ai.model)
}

pub(crate) fn save_ai_connection(base_url: &str, model: &str) -> Result<(), Box<dyn Error>> {
    save("ai", |values| {
        values.insert("base_url".into(), base_url.into());
        values.insert("model".into(), model.into());
    })?;
    reload();
    Ok(())
}

pub(crate) fn ai_mode() -> crate::business::ai::Mode {
    startup().ai.mode
}

pub(crate) fn save_ai_mode(value: crate::business::ai::Mode) -> Result<(), Box<dyn Error>> {
    save("ai", |values| {
        values.insert("mode".into(), toml::Value::try_from(value).expect("AI mode serializes"));
    })?;
    reload();
    Ok(())
}

pub(crate) fn ai_visibility() -> ExecutionVisibility {
    startup().ai.execution_visibility
}

pub(crate) fn save_ai_visibility(value: ExecutionVisibility) -> Result<(), Box<dyn Error>> {
    save("ai", |values| {
        values.insert(
            "execution_visibility".into(),
            toml::Value::try_from(value).expect("AI visibility serializes"),
        );
    })?;
    reload();
    Ok(())
}

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct SystemSection {
    appearance: Appearance,
    font: Typography,
    terminal: TerminalPreferences,
    window: WindowPreferences,
    renderer: RendererPreferences,
    ui: UiPreferences,
}

impl SystemSection {
    pub(crate) fn validate(&self) -> Result<(), String> {
        validate_font(&self.font).map_err(|error| error.to_string())?;
        Ok(())
    }
}

pub(crate) fn sync_export() -> Result<SystemSection, String> {
    let path = config_path().ok_or_else(|| "找不到配置目录".to_owned())?;
    let config = read_or_create(&path).map_err(|error| error.to_string())?;
    let section = SystemSection {
        appearance: config.appearance,
        font: config.font,
        terminal: config.terminal,
        window: config.window,
        renderer: config.renderer,
        ui: config.ui,
    };
    section.validate()?;
    Ok(section)
}

pub(crate) fn sync_import(mut section: SystemSection) -> Result<(), String> {
    section.appearance.light = section
        .appearance
        .tone
        .is_light()
        .unwrap_or(section.appearance.light);
    section.validate()?;
    let path = config_path().ok_or_else(|| "找不到配置目录".to_owned())?;
    let mut current = match fs::read_to_string(&path) {
        Ok(source) => source
            .parse::<toml::Table>()
            .map_err(|error| error.to_string())?,
        Err(error) if error.kind() == io::ErrorKind::NotFound => toml::Table::new(),
        Err(error) => return Err(error.to_string()),
    };
    let incoming_sections = toml::Table::try_from(&section).map_err(|error| error.to_string())?;
    for (name, value) in incoming_sections {
        current.insert(name, value);
    }
    let directory = path.parent().ok_or_else(|| "找不到配置目录".to_owned())?;
    fs::create_dir_all(directory).map_err(|error| error.to_string())?;
    let mut file = NamedTempFile::new_in(directory).map_err(|error| error.to_string())?;
    file.write_all(
        toml::to_string_pretty(&current)
            .map_err(|error| error.to_string())?
            .as_bytes(),
    )
    .map_err(|error| error.to_string())?;
    file.as_file()
        .sync_all()
        .map_err(|error| error.to_string())?;
    file.persist(&path).map_err(|error| error.to_string())?;
    Ok(())
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default, rename_all = "snake_case")]
pub(crate) struct HostPreferences {
    pub(crate) sort: HostSortKey,
    pub(crate) descending: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum HostSortKey {
    #[default]
    Default,
    Name,
    Address,
    Status,
    Recent,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum PaletteTone {
    #[default]
    Neutral,
    Ocean,
    Fog,
    Warm,
}

impl PaletteTone {
    pub(crate) fn is_light(self) -> Option<bool> {
        match self {
            Self::Neutral => None,
            Self::Ocean => Some(false),
            Self::Fog | Self::Warm => Some(true),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub(crate) struct Appearance {
    pub(crate) light: bool,
    pub(crate) tone: PaletteTone,
    // None keeps the original oShell palette.
    pub(crate) accent: Option<Accent>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum GpuMode {
    Auto,
    Software,
}

#[derive(Debug, Clone, Copy, Default, Deserialize, Serialize)]
#[serde(default)]
struct RendererPreferences {
    gpu: GpuMode,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(default)]
struct UiPreferences {
    language: crate::i18n::Language,
    show_content: bool,
}

impl Default for UiPreferences {
    fn default() -> Self {
        Self {
            language: Default::default(),
            show_content: false,
        }
    }
}

impl Default for GpuMode {
    fn default() -> Self {
        Self::Auto
    }
}

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(default)]
struct WindowPreferences {
    close_behavior: CloseBehavior,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum CloseBehavior {
    #[default]
    Ask,
    Tray,
    Exit,
}

pub(crate) fn close_behavior() -> CloseBehavior {
    startup().window.close_behavior
}

pub(crate) fn gpu_mode() -> GpuMode {
    startup().renderer.gpu
}

pub(crate) fn save_gpu_mode(mode: GpuMode) -> Result<(), Box<dyn Error>> {
    save("renderer", |values| {
        values.insert(
            "gpu".into(),
            toml::Value::try_from(mode).expect("GPU mode serializes"),
        );
    })
}

/// Applied before any runtime threads start, so the iced backend selection respects it.
pub(crate) fn apply_gpu_mode() {
    if gpu_mode() == GpuMode::Software {
        // Safety: called from `main` before iced starts worker threads.
        unsafe {
            env::set_var("ICED_BACKEND", "tiny-skia");
        }
    }
}

pub(crate) fn language() -> crate::i18n::Language {
    startup().ui.language
}

pub(crate) fn save_language(language: crate::i18n::Language) -> Result<(), Box<dyn Error>> {
    save("ui", |values| {
        values.insert(
            "language".into(),
            toml::Value::try_from(language).expect("language serializes"),
        );
    })
}

pub(crate) fn show_content() -> bool {
    startup().ui.show_content
}

pub(crate) fn save_show_content(show: bool) -> Result<(), Box<dyn Error>> {
    save("ui", |values| {
        values.insert("show_content".into(), show.into());
    })?;
    reload();
    Ok(())
}

pub(crate) fn save_close_behavior(behavior: CloseBehavior) -> Result<(), Box<dyn Error>> {
    save("window", |values| {
        values.insert(
            "close_behavior".into(),
            toml::Value::try_from(behavior).expect("close behavior serializes"),
        );
    })
}

pub(crate) fn host_preferences() -> HostPreferences {
    startup().hosts
}

pub(crate) fn save_host_preferences(preferences: HostPreferences) -> Result<(), Box<dyn Error>> {
    let table = toml::Table::try_from(preferences).map_err(io::Error::other)?;
    save("hosts", |values| *values = table)
}

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(default)]
struct TerminalPreferences {
    multiline_paste: MultilinePaste,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum MultilinePaste {
    #[default]
    Ask,
    Allow,
    Deny,
}

impl MultilinePaste {
    pub(crate) const ALL: [Self; 3] = [Self::Ask, Self::Allow, Self::Deny];

    pub(crate) fn title(self) -> &'static str {
        match self {
            Self::Ask => "每次确认",
            Self::Allow => "始终允许",
            Self::Deny => "始终取消",
        }
    }
}

pub(crate) fn multiline_paste() -> MultilinePaste {
    startup().terminal.multiline_paste
}

pub(crate) fn save_multiline_paste(policy: MultilinePaste) -> Result<(), Box<dyn Error>> {
    save("terminal", |values| write_multiline_paste(values, policy))
}

fn write_multiline_paste(values: &mut toml::Table, policy: MultilinePaste) {
    let value = match policy {
        MultilinePaste::Ask => "ask",
        MultilinePaste::Allow => "allow",
        MultilinePaste::Deny => "deny",
    };
    values.insert("multiline_paste".into(), value.into());
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(try_from = "String", into = "String")]
pub(crate) struct Accent(pub(crate) u8, pub(crate) u8, pub(crate) u8);

impl TryFrom<String> for Accent {
    type Error = &'static str;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        let value = value.trim().strip_prefix('#').unwrap_or(value.trim());
        if value.len() != 6 || !value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err("请输入六位十六进制颜色，例如 #4285D7。");
        }
        let rgb = u32::from_str_radix(value, 16).map_err(|_| "颜色格式不正确")?;
        Ok(Self((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8))
    }
}

impl From<Accent> for String {
    fn from(color: Accent) -> Self {
        format!("#{:02X}{:02X}{:02X}", color.0, color.1, color.2)
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub(crate) struct Typography {
    pub(crate) family: String,
    pub(crate) cjk_family: String,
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
    &startup().font
}

fn storage() -> &'static RwLock<&'static Config> {
    static CONFIG: OnceLock<RwLock<&'static Config>> = OnceLock::new();
    CONFIG.get_or_init(|| RwLock::new(Box::leak(Box::new(load()))))
}

fn startup() -> &'static Config {
    *storage().read().unwrap_or_else(|error| error.into_inner())
}

pub(crate) fn reload() {
    let next: &'static Config = Box::leak(Box::new(load()));
    *storage().write().unwrap_or_else(|error| error.into_inner()) = next;
}

pub(crate) fn appearance() -> Appearance {
    startup().appearance
}

pub(crate) fn save_appearance(appearance: Appearance) -> Result<(), Box<dyn Error>> {
    save("appearance", |values| {
        values.insert("light".into(), appearance.light.into());
        values.insert(
            "tone".into(),
            toml::Value::try_from(appearance.tone).expect("palette tone serializes"),
        );
        if let Some(accent) = appearance.accent {
            values.insert("accent".into(), String::from(accent).into());
        } else {
            values.remove("accent");
        }
    })
}

pub(crate) fn save_typography(font: &Typography) -> Result<(), Box<dyn Error>> {
    validate_font(font)?;
    save("font", |values| {
        values.insert("family".into(), font.family.clone().into());
        values.insert("cjk_family".into(), font.cjk_family.clone().into());
        values.insert("size".into(), f64::from(font.size).into());
        values.insert("line_height".into(), f64::from(font.line_height).into());
    })
}

fn save(section: &str, edit: impl FnOnce(&mut toml::Table)) -> Result<(), Box<dyn Error>> {
    let path = config_path().ok_or_else(|| io::Error::other("找不到配置目录"))?;
    save_at(&path, section, edit)
}

fn save_at(
    path: &Path,
    section: &str,
    edit: impl FnOnce(&mut toml::Table),
) -> Result<(), Box<dyn Error>> {
    let mut table = match fs::read_to_string(path) {
        Ok(source) => source.parse::<toml::Table>()?,
        Err(error) if error.kind() == io::ErrorKind::NotFound => toml::Table::new(),
        Err(error) => return Err(error.into()),
    };
    let values = table
        .entry(section.to_owned())
        .or_insert_with(|| toml::Value::Table(toml::Table::new()))
        .as_table_mut()
        .ok_or_else(|| io::Error::other("配置节不是一个表"))?;
    edit(values);

    let directory = path
        .parent()
        .ok_or_else(|| io::Error::other("找不到配置目录"))?;
    fs::create_dir_all(directory)?;
    let mut file = NamedTempFile::new_in(directory)?;
    file.write_all(toml::to_string_pretty(&table)?.as_bytes())?;
    file.as_file().sync_all()?;
    file.persist(path)?;
    Ok(())
}

// Shortcut choices are per-machine and not part of portable preferences.
pub(crate) fn shortcut_bindings() -> crate::shortcuts::Bindings {
    config_path()
        .and_then(|path| fs::read_to_string(path).ok())
        .and_then(|source| source.parse::<toml::Table>().ok())
        .and_then(|table| table.get("shortcuts").cloned())
        .and_then(|value| value.try_into::<crate::shortcuts::Bindings>().ok())
        .and_then(|bindings| bindings.validated().ok())
        .unwrap_or_default()
}

pub(crate) fn save_shortcut_bindings(
    bindings: &crate::shortcuts::Bindings,
) -> Result<(), Box<dyn Error>> {
    let table = toml::Table::try_from(bindings.validated().map_err(io::Error::other)?)?;
    save("shortcuts", |values| *values = table)
}

pub(crate) fn terminal_highlights() -> Vec<crate::business::terminal_highlights::Rule> {
    let rules = config_path()
        .and_then(|path| fs::read_to_string(path).ok())
        .and_then(|source| source.parse::<toml::Table>().ok())
        .and_then(|table| table.get("terminal_highlights").cloned())
        .and_then(|value| {
            value
                .try_into::<crate::business::terminal_highlights::Stored>()
                .ok()
        })
        .map(|stored| stored.rules);
    rules
        .filter(|rules| crate::business::terminal_highlights::Plan::compile(rules).is_ok())
        .unwrap_or_else(crate::business::terminal_highlights::presets)
}

pub(crate) fn save_terminal_highlights(
    rules: &[crate::business::terminal_highlights::Rule],
) -> Result<(), Box<dyn Error>> {
    let table = toml::Table::try_from(crate::business::terminal_highlights::Stored {
        rules: rules.to_vec(),
    })?;
    save("terminal_highlights", |values| *values = table)
}

// Wallpaper is local-only and intentionally excluded from the portable Config.
pub(crate) fn background() -> crate::system::background::Preferences {
    config_path()
        .and_then(|path| fs::read_to_string(path).ok())
        .and_then(|source| source.parse::<toml::Table>().ok())
        .and_then(|table| table.get("background").cloned())
        .and_then(|value| value.try_into().ok())
        .unwrap_or_default()
}

pub(crate) fn save_background(
    preferences: crate::system::background::Preferences,
) -> Result<(), Box<dyn Error>> {
    let table = toml::Table::try_from(preferences)?;
    save("background", |values| *values = table)
}

const PORTABLE_LIMIT: u64 = 64 * 1024;

pub(crate) fn export_preferences(path: &Path) -> Result<(), Box<dyn Error>> {
    let active = config_path().ok_or_else(|| io::Error::other("找不到配置目录"))?;
    let config = read_or_create(&active)?;
    let directory = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .ok_or_else(|| io::Error::other("请输入完整文件路径"))?;
    let mut file = NamedTempFile::new_in(directory)?;
    file.write_all(toml::to_string_pretty(&config)?.as_bytes())?;
    file.as_file().sync_all()?;
    file.persist_noclobber(path).map_err(|error| error.error)?;
    Ok(())
}

pub(crate) fn import_preferences(path: &Path) -> Result<(), Box<dyn Error>> {
    let mut input = String::new();
    if !fs::metadata(path)?.is_file() {
        return Err(io::Error::other("请选择普通 TOML 文件").into());
    }
    let file = fs::File::open(path)?;
    file.take(PORTABLE_LIMIT + 1).read_to_string(&mut input)?;
    if input.len() as u64 > PORTABLE_LIMIT {
        return Err(io::Error::other("配置文件超过 64 KiB").into());
    }
    let active = config_path().ok_or_else(|| io::Error::other("找不到配置目录"))?;
    replace_preferences(&active, parse(&input)?)?;
    reload();
    Ok(())
}

pub(crate) fn reset_preferences() -> Result<(), Box<dyn Error>> {
    let active = config_path().ok_or_else(|| io::Error::other("找不到配置目录"))?;
    replace_preferences_inner(&active, Config::default(), true)?;
    reload();
    Ok(())
}

fn replace_preferences(path: &Path, config: Config) -> Result<(), Box<dyn Error>> {
    replace_preferences_inner(path, config, false)
}

fn replace_preferences_inner(
    path: &Path,
    config: Config,
    reset: bool,
) -> Result<(), Box<dyn Error>> {
    let mut current = match fs::read_to_string(path) {
        Ok(source) => source.parse::<toml::Table>()?,
        Err(error) if error.kind() == io::ErrorKind::NotFound => toml::Table::new(),
        Err(error) => return Err(error.into()),
    };
    if reset {
        current.remove("background");
        current.remove("shortcuts");
    }
    let incoming: toml::Table = toml::to_string(&config)?.parse()?;
    for section in [
        "appearance",
        "font",
        "terminal",
        "window",
        "renderer",
        "ui",
        "ai",
    ] {
        let target = current
            .entry(section.to_owned())
            .or_insert_with(|| toml::Value::Table(toml::Table::new()))
            .as_table_mut()
            .ok_or_else(|| io::Error::other("配置节不是一个表"))?;
        if section == "appearance" {
            target.remove("accent");
        }
        target.extend(
            incoming[section]
                .as_table()
                .expect("portable config section")
                .clone(),
        );
    }
    let directory = path
        .parent()
        .ok_or_else(|| io::Error::other("找不到配置目录"))?;
    fs::create_dir_all(directory)?;
    let mut file = NamedTempFile::new_in(directory)?;
    file.write_all(toml::to_string_pretty(&current)?.as_bytes())?;
    file.as_file().sync_all()?;
    file.persist(path)?;
    Ok(())
}

pub(crate) fn saved_preferences() -> (
    Appearance,
    Typography,
    MultilinePaste,
    CloseBehavior,
    GpuMode,
) {
    let config = config_path()
        .and_then(|path| read_or_create(&path).ok())
        .unwrap_or_default();
    (
        config.appearance,
        config.font,
        config.terminal.multiline_paste,
        config.window.close_behavior,
        config.renderer.gpu,
    )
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
    base.map(|base| {
        base.join(crate::system::PROFILE.directory)
            .join("config.toml")
    })
}

fn load() -> Config {
    let Some(path) = config_path() else {
        return Config::default();
    };
    read_or_create(&path).unwrap_or_else(|_| {
        use crate::system::logging::{self, Event};
        logging::record(Event::ConfigDefaults);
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
    let mut config: Config = toml::from_str(source)?;
    config.appearance.light = config
        .appearance
        .tone
        .is_light()
        .unwrap_or(config.appearance.light);
    validate_font(&config.font)?;
    Ok(config)
}

fn validate_font(font: &Typography) -> Result<(), Box<dyn Error>> {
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
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn application_content_visibility_defaults_to_hidden_and_persists() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        fs::write(&path, "[ui]\nlanguage = 'english'\n[external]\nkeep = true\n").unwrap();

        let existing = read_or_create(&path).unwrap();
        assert!(!existing.ui.show_content);
        assert_eq!(existing.ui.language, crate::i18n::Language::English);

        for show in [false, true] {
            save_at(&path, "ui", |values| {
                values.insert("show_content".into(), show.into());
            })
            .unwrap();
            let saved = read_or_create(&path).unwrap();
            assert_eq!(saved.ui.show_content, show);
            assert_eq!(saved.ui.language, crate::i18n::Language::English);
            let table: toml::Table = fs::read_to_string(&path).unwrap().parse().unwrap();
            assert_eq!(table["external"]["keep"].as_bool(), Some(true));
        }
    }

    #[test]
    fn application_content_visibility_survives_sync_and_older_preferences() {
        let old: SystemSection = toml::from_str("[ui]\nlanguage = 'english'\n").unwrap();
        assert!(!old.ui.show_content);

        let mut hidden = old;
        hidden.ui.show_content = false;
        let serialized = toml::to_string(&hidden).unwrap();
        let restored: SystemSection = toml::from_str(&serialized).unwrap();
        assert!(!restored.ui.show_content);

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        fs::write(&path, "[ui]\nshow_content = true\n").unwrap();
        replace_preferences(&path, parse("[ui]\nlanguage = 'english'\n").unwrap()).unwrap();
        assert!(!read_or_create(&path).unwrap().ui.show_content);
    }

    #[test]
    fn assistant_mode_defaults_to_qa_and_persists_independently() {
        use crate::business::ai::Mode;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        fs::write(&path, "[ai]\nexecution_visibility = \"explicit\"\n").unwrap();
        assert_eq!(read_or_create(&path).unwrap().ai.mode, Mode::Qa);
        save_at(&path, "ai", |values| {
            values.insert("mode".into(), toml::Value::try_from(Mode::Agent).unwrap());
        }).unwrap();
        let config = read_or_create(&path).unwrap();
        assert_eq!(config.ai.mode, Mode::Agent);
        assert_eq!(config.ai.execution_visibility, ExecutionVisibility::Explicit);
    }

    #[test]
    fn ai_visibility_is_implicit_by_default_and_persists_without_overwriting_other_preferences() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        fs::write(&path, "[external]\nkeep = true\n").unwrap();
        assert_eq!(
            read_or_create(&path).unwrap().ai.execution_visibility,
            ExecutionVisibility::Implicit
        );
        save_at(&path, "ai", |values| {
            values.insert(
                "execution_visibility".into(),
                toml::Value::try_from(ExecutionVisibility::Explicit).unwrap(),
            );
        })
        .unwrap();
        assert_eq!(
            read_or_create(&path).unwrap().ai.execution_visibility,
            ExecutionVisibility::Explicit
        );
        let table: toml::Table = fs::read_to_string(&path).unwrap().parse().unwrap();
        assert_eq!(table["external"]["keep"].as_bool(), Some(true));
    }

    #[test]
    fn highlight_rule_toml_roundtrip_does_not_replace_other_preferences() {
        use crate::business::terminal_highlights::{Plan, Stored, presets};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        fs::write(&path, "[external]\nkeep = true\n").unwrap();
        let mut rules = presets();
        rules[0].enabled = false;
        save_at(&path, "terminal_highlights", |values| {
            *values = toml::Table::try_from(Stored {
                rules: rules.clone(),
            })
            .unwrap()
        })
        .unwrap();
        let table = fs::read_to_string(&path)
            .unwrap()
            .parse::<toml::Table>()
            .unwrap();
        assert_eq!(table["external"]["keep"].as_bool(), Some(true));
        let stored: Stored = table["terminal_highlights"].clone().try_into().unwrap();
        assert_eq!(stored.rules, rules);
        assert!(Plan::compile(&stored.rules).is_ok());
    }

    #[test]
    fn appearance_round_trip_and_reset_preserves_other_toml_values() {
        let home = tempfile::tempdir().unwrap();
        let path = home.path().join("oShell/config.toml");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(
            &path,
            "[font]\nsize = 16.0\n[unmanaged]\nflags = [true, false]\n[appearance]\nfuture_key = 42\n",
        )
        .unwrap();
        save_at(&path, "appearance", |values| {
            values.insert("light".into(), true.into());
            values.insert("accent".into(), String::from(Accent(60, 15, 240)).into());
        })
        .unwrap();
        let restored = read_or_create(&path).unwrap();
        assert_eq!(
            restored.appearance,
            Appearance {
                light: true,
                tone: PaletteTone::Neutral,
                accent: Some(Accent(60, 15, 240)),
            }
        );
        assert_eq!(restored.font.size, 16.0);
        save_at(&path, "appearance", |values| {
            values.remove("accent");
        })
        .unwrap();
        let source = fs::read_to_string(path).unwrap();
        let preserved = source.parse::<toml::Table>().unwrap();
        assert!(parse(&source).unwrap().appearance.accent.is_none());
        assert_eq!(preserved["appearance"]["future_key"].as_integer(), Some(42));
        assert_eq!(preserved["unmanaged"]["flags"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn old_configs_ask_and_close_preferences_survive_restarts() {
        let home = tempfile::tempdir().unwrap();
        let path = home.path().join("config.toml");
        fs::write(&path, "[terminal]\nmultiline_paste = 'deny'").unwrap();
        assert_eq!(
            read_or_create(&path).unwrap().window.close_behavior,
            CloseBehavior::Ask
        );
        for behavior in [CloseBehavior::Tray, CloseBehavior::Exit] {
            save_at(&path, "window", |table| {
                table.insert(
                    "close_behavior".into(),
                    toml::Value::try_from(behavior).unwrap(),
                );
            })
            .unwrap();
            let loaded = read_or_create(&path).unwrap();
            assert_eq!(loaded.window.close_behavior, behavior);
            assert_eq!(loaded.terminal.multiline_paste, MultilinePaste::Deny);
        }
        replace_preferences(&path, Config::default()).unwrap();
        assert_eq!(
            read_or_create(&path).unwrap().window.close_behavior,
            CloseBehavior::Ask
        );
    }

    #[test]
    fn importing_and_resetting_preferences_preserves_unmanaged_settings() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        fs::write(
            &path,
            "[external]
keep = 'yes'
[terminal]
extra = true
[appearance]
accent = '#112233'",
        )
        .unwrap();
        let incoming = parse(
            "[appearance]
light = true
[terminal]
multiline_paste = 'deny'",
        )
        .unwrap();
        replace_preferences(&path, incoming).unwrap();
        let source = fs::read_to_string(&path).unwrap();
        assert!(!source.contains("accent"));
        assert!(parse(&source).unwrap().appearance.light);
        assert_eq!(
            parse(&source).unwrap().terminal.multiline_paste,
            MultilinePaste::Deny
        );
        replace_preferences(&path, Config::default()).unwrap();
        let table: toml::Table = fs::read_to_string(&path).unwrap().parse().unwrap();
        assert_eq!(table["external"]["keep"].as_str(), Some("yes"));
        assert_eq!(table["terminal"]["extra"].as_bool(), Some(true));
        assert!(!read_or_create(&path).unwrap().appearance.light);
    }

    #[test]
    fn wallpaper_is_local_to_the_profile_and_reset_does_not_touch_other_keys() {
        use crate::system::background::{Align, Fit, Preferences, Slot};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        fs::write(&path, "[external]\nkeep = true").unwrap();
        let wallpaper = Preferences {
            slot: Some(Slot::B),
            opacity: 72,
            fit: Fit::Contain,
            x: Align::End,
            ..Preferences::default()
        };
        save_at(&path, "background", |table| {
            *table = toml::Table::try_from(wallpaper).unwrap()
        })
        .unwrap();
        let portable = read_or_create(&path).unwrap();
        assert!(!toml::to_string(&portable).unwrap().contains("[background]"));
        replace_preferences(&path, parse("[background]\nopacity = 13").unwrap()).unwrap();
        let table: toml::Table = fs::read_to_string(&path).unwrap().parse().unwrap();
        assert_eq!(
            table["background"]
                .clone()
                .try_into::<Preferences>()
                .unwrap(),
            wallpaper
        );
        replace_preferences_inner(&path, Config::default(), true).unwrap();
        let table: toml::Table = fs::read_to_string(&path).unwrap().parse().unwrap();
        assert!(!table.contains_key("background"));
        assert_eq!(table["external"]["keep"].as_bool(), Some(true));
    }

    #[test]
    fn invalid_config_is_not_overwritten_and_hex_is_strict() {
        let home = tempfile::tempdir().unwrap();
        let path = home.path().join("config.toml");
        fs::write(&path, "[font\n").unwrap();
        assert!(save_at(&path, "appearance", |_| {}).is_err());
        assert_eq!(fs::read_to_string(path).unwrap(), "[font\n");
        assert_eq!(
            Accent::try_from(" #ffA103 ".to_owned()).unwrap(),
            Accent(255, 161, 3)
        );
        assert!(Accent::try_from("#12345".to_owned()).is_err());
        assert!(Accent::try_from("#123456ff".to_owned()).is_err());
        assert!(Accent::try_from("１２３".to_owned()).is_err());
    }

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

#[cfg(test)]
mod multiline_paste_tests {
    use super::*;

    #[test]
    fn remembers_both_decisions_and_resets_in_existing_config() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("config.toml");
        fs::write(&path, "[appearance]\nlight = true\n").unwrap();
        for policy in [
            MultilinePaste::Allow,
            MultilinePaste::Deny,
            MultilinePaste::Ask,
        ] {
            save_at(&path, "terminal", |table| {
                write_multiline_paste(table, policy)
            })
            .unwrap();
            let config: Config = toml::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
            assert_eq!(config.terminal.multiline_paste, policy);
            assert!(config.appearance.light);
        }
        let prior: Config = toml::from_str("[appearance]\nlight = true\n").unwrap();
        assert_eq!(prior.terminal.multiline_paste, MultilinePaste::Ask);
    }
}

#[cfg(test)]
mod gpu_mode_tests {
    use super::*;

    #[test]
    fn gpu_mode_defaults_to_auto_and_roundtrips() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        fs::write(&path, "[appearance]\nlight = true\n").unwrap();
        assert_eq!(read_or_create(&path).unwrap().renderer.gpu, GpuMode::Auto);
        save_at(&path, "renderer", |values| {
            values.insert(
                "gpu".into(),
                toml::Value::try_from(GpuMode::Software).unwrap(),
            );
        })
        .unwrap();
        let loaded = read_or_create(&path).unwrap();
        assert_eq!(loaded.renderer.gpu, GpuMode::Software);
        assert!(loaded.appearance.light);
    }
}
