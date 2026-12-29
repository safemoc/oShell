use crate::style::control::button;
use iced::{
    Element, Fill,
    widget::{column, container, row},
};

use crate::{
    config::{self, Accent, Appearance, PaletteTone, Typography},
    style::{
        self, ACCENT, FIELD, PANEL, RED, SIDEBAR, caption, heading, input, secondary, selected,
        surface, ui_input, ui_text,
    },
};

const PALETTES: [(&str, Option<Accent>); 5] = [
    ("默认蓝", None),
    ("紫罗兰", Some(Accent(124, 88, 210))),
    ("青绿", Some(Accent(16, 132, 122))),
    ("珊瑚", Some(Accent(205, 80, 88))),
    ("琥珀", Some(Accent(176, 108, 24))),
];

#[derive(Debug, Clone)]
pub(crate) enum Edit {
    Light(bool),
    Theme(PaletteTone, bool),
    Accent(Option<Accent>),
    Hex(String),
    ApplyHex,
    FontFamily(String),
    CjkFamily(String),
    FontSize(String),
    LineHeight(String),
    SaveFont,
    ResetFont,
}

pub(super) struct Preferences {
    pub(super) palette: Appearance,
    hex: String,
    font: FontForm,
    palette_status: Option<(String, bool)>,
    font_status: Option<(String, bool)>,
}

impl Default for Preferences {
    fn default() -> Self {
        let palette = config::appearance();
        let active = config::typography();
        let mut font = FontForm::from(active);
        font.cjk_family = active.cjk_family().into();
        Self {
            palette,
            hex: palette.accent.map(String::from).unwrap_or_default(),
            font,
            palette_status: None,
            font_status: None,
        }
    }
}

struct FontForm {
    family: String,
    cjk_family: String,
    size: String,
    line_height: String,
}

impl From<&Typography> for FontForm {
    fn from(font: &Typography) -> Self {
        Self {
            family: font.family.clone(),
            cjk_family: font.cjk_family.clone(),
            size: font.size.to_string(),
            line_height: font.line_height.to_string(),
        }
    }
}

impl FontForm {
    fn validate(&self) -> Result<Typography, &'static str> {
        fn family(text: &str) -> Result<String, &'static str> {
            let text = text.trim();
            if text.is_empty() || text.chars().count() > 100 || text.chars().any(char::is_control) {
                return Err("请输入 1 至 100 个字符的字体族名称。");
            }
            Ok(text.into())
        }
        fn number(
            text: &str,
            min: f32,
            max: f32,
            message: &'static str,
        ) -> Result<f32, &'static str> {
            text.trim()
                .parse::<f32>()
                .ok()
                .filter(|value| (min..=max).contains(value))
                .ok_or(message)
        }
        Ok(Typography {
            family: family(&self.family)?,
            cjk_family: family(&self.cjk_family)?,
            size: number(&self.size, 8.0, 36.0, "字号须在 8 至 36 之间。")?,
            line_height: number(
                &self.line_height,
                1.0,
                2.5,
                "行高倍率须在 1.0 至 2.5 之间。",
            )?,
        })
    }
}

impl Preferences {
    pub(super) fn replace_saved(&mut self, palette: Appearance, font: &Typography) {
        self.palette = palette;
        self.hex = palette.accent.map(String::from).unwrap_or_default();
        self.font = FontForm::from(font);
        self.palette_status = None;
        self.font_status = None;
    }

    pub(super) fn edit(&mut self, message: Edit) {
        match message {
            Edit::Light(light) => self.edit(Edit::Theme(PaletteTone::Neutral, light)),
            Edit::Theme(tone, light) => self.save_palette(Appearance {
                light: tone.is_light().unwrap_or(light),
                tone,
                ..self.palette
            }),
            Edit::Accent(accent) => {
                self.save_palette(Appearance {
                    accent,
                    ..self.palette
                });
                self.hex = self.palette.accent.map(String::from).unwrap_or_default();
            }
            Edit::Hex(hex) => {
                self.hex = hex;
                self.palette_status = None;
            }
            Edit::ApplyHex => match Accent::try_from(self.hex.clone()) {
                Ok(accent) => self.edit(Edit::Accent(Some(accent))),
                Err(error) => self.palette_status = Some((error.into(), true)),
            },
            Edit::FontFamily(value) => {
                self.font.family = value;
                self.font_status = None;
            }
            Edit::CjkFamily(value) => {
                self.font.cjk_family = value;
                self.font_status = None;
            }
            Edit::FontSize(value) => {
                self.font.size = value;
                self.font_status = None;
            }
            Edit::LineHeight(value) => {
                self.font.line_height = value;
                self.font_status = None;
            }
            Edit::SaveFont => match self.font.validate() {
                Ok(font) => self.save_font(font),
                Err(error) => self.font_status = Some((error.into(), true)),
            },
            Edit::ResetFont => self.save_font(Typography::default()),
        }
    }

    fn save_palette(&mut self, palette: Appearance) {
        self.palette_status = Some(match config::save_appearance(palette) {
            Ok(()) => {
                self.palette = palette;
                ("已保存，即时生效。".into(), false)
            }
            Err(_) => {
                use crate::system::logging::{self, Event};
                logging::record(Event::AppearanceWriteFailed);
                ("未保存。请检查配置文件和目录是否可写。".into(), true)
            }
        });
    }

    fn save_font(&mut self, font: Typography) {
        self.font_status = Some(match config::save_typography(&font) {
            Ok(()) => {
                self.font = FontForm::from(&font);
                ("已保存。重启 oShell 后生效。".into(), false)
            }
            Err(_) => {
                use crate::system::logging::{self, Event};
                logging::record(Event::FontWriteFailed);
                ("未保存。请检查配置文件和目录是否可写。".into(), true)
            }
        });
    }

    pub(super) fn theme_view(&self) -> Element<'_, Edit> {
        let mode = |label, tone, light| {
            let appearance = Appearance {
                tone,
                light,
                ..self.palette
            };
            let preview = style::theme(appearance);
            let active = self.palette.tone == tone && self.palette.light == light;
            let strip = row([SIDEBAR, FIELD, ACCENT].into_iter().map(|role| {
                let color = role.resolve(&preview);
                container(iced::widget::Space::new())
                    .width(16)
                    .height(16)
                    .style(move |_| container::Style {
                        background: Some(color.into()),
                        border: iced::Border {
                            radius: 5.0.into(),
                            width: 1.0,
                            color: iced::Color::from_rgba8(100, 116, 139, 0.18),
                        },
                        ..Default::default()
                    })
                    .into()
            }))
            .spacing(3);
            button(
                column![strip, ui_text(label)]
                    .align_x(iced::Center)
                    .spacing(6),
            )
            .padding([8, 8])
            .on_press(Edit::Theme(tone, light))
            .style(if active { selected } else { secondary })
        };
        column![
            heading("应用主题"),
            caption("切换整个窗口的深浅配色，与右下角灯泡同步。"),
            row![
                mode("深色", PaletteTone::Neutral, false),
                mode("浅色", PaletteTone::Neutral, true),
                mode("深海蓝", PaletteTone::Ocean, false),
                mode("雾蓝", PaletteTone::Fog, true),
                mode("暖灰", PaletteTone::Warm, true),
            ]
            .spacing(8)
            .wrap(),
            notice(&self.palette_status),
        ]
        .spacing(12)
        .into()
    }

    pub(super) fn accent_view(&self) -> Element<'_, Edit> {
        let color = |(name, accent): (&'static str, Option<Accent>)| {
            let swatch = container(ui_text(" "))
                .width(14)
                .height(14)
                .style(move |theme| {
                    surface(
                        theme,
                        accent.map(style::accent_swatch).unwrap_or_else(|| {
                            style::default_accent(self.palette.tone, style::is_light(theme))
                        }),
                        7,
                    )
                });
            button(row![swatch, ui_text(name)].align_y(iced::Center).spacing(7))
                .padding([7, 10])
                .on_press(Edit::Accent(accent))
                .style(if self.palette.accent == accent {
                    selected
                } else {
                    secondary
                })
                .into()
        };
        column![
            heading("界面强调色"),
            caption("影响按钮、选中项及输入框焦点。不改变终端 ANSI 颜色。"),
            row(PALETTES[..3].iter().copied().map(color)).spacing(8),
            row(PALETTES[3..].iter().copied().map(color)).spacing(8),
            caption("自定义颜色"),
            row![
                form_input("#4285D7", &self.hex, Edit::Hex)
                    .width(112)
                    .on_submit(Edit::ApplyHex),
                button(ui_text("应用颜色"))
                    .style(style::primary)
                    .on_press(Edit::ApplyHex),
            ]
            .spacing(8),
            caption("颜色会按当前主题调整明暗，保证可读。选「默认蓝」即可重置。"),
            notice(&self.palette_status),
        ]
        .spacing(12)
        .into()
    }

    pub(super) fn font_view(&self) -> Element<'_, Edit> {
        column![
            heading("软件字体"),
            caption("界面和终端共用这些设置，保存后重启 oShell 生效。"),
            caption("英文字体 · 推荐等宽字体"),
            form_input(
                config::DEFAULT_LATIN_FAMILY,
                &self.font.family,
                Edit::FontFamily
            )
            .width(300),
            caption("中文字体"),
            form_input(
                config::DEFAULT_CJK_FAMILY,
                &self.font.cjk_family,
                Edit::CjkFamily
            )
            .width(300),
            caption("字号 · 8–36 px"),
            form_input("13", &self.font.size, Edit::FontSize).width(116),
            caption("行高倍率 · 1.0–2.5"),
            form_input("1.2", &self.font.line_height, Edit::LineHeight).width(116),
            container(caption(
                "可填写系统已安装字体的族名称；默认字体随软件提供。"
            ))
            .padding(10)
            .width(Fill)
            .style(|theme| surface(theme, FIELD, 6)),
            row![
                button(ui_text("保存字体"))
                    .padding([7, 10])
                    .on_press(Edit::SaveFont)
                    .style(style::primary),
                choice("恢复默认字体", false, Edit::ResetFont),
            ]
            .spacing(8),
            notice(&self.font_status),
        ]
        .spacing(9)
        .into()
    }
}

fn notice(status: &Option<(String, bool)>) -> Element<'_, Edit> {
    match status {
        Some((message, true)) => ui_text(message.as_str()).style(RED.text_style()).into(),
        Some((message, false)) => caption(message.as_str()).into(),
        None => container("").style(|theme| surface(theme, PANEL, 0)).into(),
    }
}

fn choice(label: &'static str, active: bool, action: Edit) -> Element<'static, Edit> {
    button(ui_text(label))
        .padding([7, 10])
        .on_press(action)
        .style(if active { selected } else { secondary })
        .into()
}

fn form_input<'a>(
    placeholder: &'static str,
    value: &'a str,
    change: impl Fn(String) -> Edit + 'a,
) -> iced::widget::TextInput<'a, Edit> {
    ui_input(placeholder, value)
        .on_input(change)
        .padding([7, 10])
        .style(input)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn font_input_checks_ranges_and_families() {
        let mut form = FontForm::from(&Typography::default());
        assert_eq!(form.validate().unwrap(), Typography::default());
        form.line_height = "NaN".into();
        assert!(form.validate().is_err());
        form.line_height = "1.5".into();
        form.size = "40".into();
        assert!(form.validate().is_err());
        form.size = "16".into();
        form.family.clear();
        assert!(form.validate().is_err());
        form.family = " Custom Mono ".into();
        let font = form.validate().unwrap();
        assert_eq!(font.family, "Custom Mono");
        assert_eq!(font.size, 16.0);
        assert_eq!(font.line_height, 1.5);
    }
}
