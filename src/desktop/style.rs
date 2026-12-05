use iced::{
    Border, Color, Element, Font, Theme, color, font,
    theme::Palette,
    widget::{button, container, svg, text, text_input},
};

pub(crate) const CANVAS: Color = color!(0x1c1c1e);
pub(crate) const SIDEBAR: Color = color!(0x171719);
pub(crate) const PANEL: Color = color!(0x272729);
pub(crate) const FIELD: Color = color!(0x29292c);
pub(crate) const BORDER: Color = color!(0x39393d);
pub(crate) const MUTED: Color = color!(0xa7a7ae);
pub(crate) const TEXT: Color = color!(0xededf0);
pub(crate) const ACCENT: Color = color!(0x60adff);
pub(crate) const ACCENT_SURFACE: Color = color!(0x23354c);
pub(crate) const RED: Color = color!(0xf48c8c);
pub(crate) const GOLD: Color = color!(0xdcbe84);
pub(crate) const SUCCESS: Color = color!(0x54cd76);
pub(crate) const ON_PRIMARY: Color = color!(0xffffff);
pub(crate) const SCRIM: Color = Color {
    a: 0.73,
    ..color!(0x09090b)
};
const STRONG: Font = Font {
    weight: font::Weight::Bold,
    ..Font::DEFAULT
};

pub(super) fn theme() -> Theme {
    Theme::custom(
        "oShell",
        Palette {
            background: CANVAS,
            text: TEXT,
            primary: ACCENT,
            success: SUCCESS,
            warning: GOLD,
            danger: RED,
        },
    )
}

pub(crate) fn input(theme: &Theme, status: text_input::Status) -> text_input::Style {
    let mut style = text_input::default(theme, status);
    style.background = FIELD.into();
    style.border = Border {
        color: if matches!(status, text_input::Status::Focused { .. }) {
            ACCENT
        } else {
            BORDER
        },
        width: 1.0,
        radius: 6.0.into(),
    };
    style.placeholder = color!(0x9a9aa2);
    style.value = TEXT;
    style.selection = ACCENT_SURFACE;
    style
}

pub(crate) fn heading<'a>(value: impl text::IntoFragment<'a>, size: u32) -> text::Text<'a> {
    text(value).size(size).font(STRONG).color(TEXT)
}

pub(crate) fn caption<'a>(value: impl text::IntoFragment<'a>) -> text::Text<'a> {
    text(value).size(12).color(MUTED)
}

pub(crate) fn surface(color: Color, radius: u8) -> container::Style {
    container::Style::default()
        .background(color)
        .border(Border {
            radius: f32::from(radius).into(),
            ..Border::default()
        })
}

pub(crate) fn card(color: Color, radius: u8) -> container::Style {
    container::Style {
        border: Border {
            color: BORDER,
            width: 1.0,
            radius: f32::from(radius).into(),
        },
        ..surface(color, radius)
    }
}

fn painted(
    status: button::Status,
    background: Option<Color>,
    hover: Color,
    text_color: Color,
) -> button::Style {
    let background = match status {
        button::Status::Hovered | button::Status::Pressed => Some(hover),
        _ => background,
    };
    let mut style = button::Style {
        background: background.map(Into::into),
        text_color,
        border: Border {
            radius: 6.0.into(),
            ..Border::default()
        },
        ..button::Style::default()
    };
    if status == button::Status::Disabled {
        style = style.with_background(BORDER);
        style.text_color = MUTED;
    }
    style
}

pub(crate) fn primary(_: &Theme, status: button::Status) -> button::Style {
    painted(status, Some(color!(0x0867cc)), color!(0x0a6bd2), ON_PRIMARY)
}
pub(crate) fn secondary(_: &Theme, status: button::Status) -> button::Style {
    painted(status, Some(color!(0x303034)), color!(0x3a3a3e), TEXT)
}
pub(crate) fn selected(_: &Theme, status: button::Status) -> button::Style {
    painted(status, Some(color!(0x343438)), color!(0x3c3c41), TEXT)
}
pub(crate) fn quiet(_: &Theme, status: button::Status) -> button::Style {
    painted(status, None, color!(0x2b2b2f), MUTED)
}

#[derive(Clone, Copy)]
pub(crate) enum Icon {
    Plus,
    Server,
    Tag,
    Star,
    Clock,
    Offline,
    More,
    Trash,
    Download,
    Key,
    Refresh,
    Sort,
    List,
    Grid,
    Fold,
    Unfold,
    ChevronDown,
    Search,
    Close,
    Arrow,
    Terminal,
    Folder,
    Code,
    Notebook,
    Database,
    Sparkles,
    Tools,
    Tasks,
    Logo,
    Settings,
    Sliders,
    Keyboard,
    Shield,
    Account,
    Cloud,
    Info,
    Chevron,
    ChevronLeft,
    Minimize,
    Maximize,
}

pub(crate) fn icon<'a, M: 'a>(kind: Icon, color: Color, size: u32) -> Element<'a, M> {
    let path = match kind {
        Icon::Plus => "M12 5v14M5 12h14",
        Icon::Server => "M4 3h16v7H4zM4 14h16v7H4zM8 7h.01M8 18h.01M13 7h4M13 18h4",
        Icon::Tag => "M3 4h8l10 10-7 7L3 10zM7.5 8h.01",
        Icon::Star => "m12 3 2.8 5.7 6.2.9-4.5 4.4 1.1 6.2-5.6-2.9-5.6 2.9 1.1-6.2L3 9.6l6.2-.9z",
        Icon::Clock => "M21 12a9 9 0 1 1-18 0 9 9 0 1 1 18 0zM12 7v5l3 2",
        Icon::Offline => "M21 12a9 9 0 1 1-18 0 9 9 0 1 1 18 0zM6 18 18 6",
        Icon::More => "M5 12h.1M12 12h.1M19 12h.1",
        Icon::Trash => "M4 7h16M9 7V4h6v3M6 7l1 13h10l1-13M10 10v7m4-7v7",
        Icon::Download => "M12 3v12m-4-4 4 4 4-4M4 15v5h16v-5",
        Icon::Key => "M13 8a5 5 0 1 1-10 0 5 5 0 0 1 10 0zm-1 4 8 8m-2-2 3-3m-5 1 2-2",
        Icon::Refresh => "M20 4v5h-5M4 20v-5h5M20 9a8 8 0 0 0-14-3m-2 9a8 8 0 0 0 14 3",
        Icon::Sort => "M8 20V4m-4 4 4-4 4 4m4-4v16m-4-4 4 4 4-4",
        Icon::List => "M9 6h11M9 12h11M9 18h11M4 6h.1M4 12h.1M4 18h.1",
        Icon::Grid => "M4 4h6v6H4zM14 4h6v6h-6zM4 14h6v6H4zM14 14h6v6h-6z",
        Icon::Fold => "m8 5 4 4 4-4m-8 14 4-4 4 4",
        Icon::Unfold => "m8 9 4-4 4 4m-8 6 4 4 4-4",
        Icon::ChevronDown => "m6 9 6 6 6-6",
        Icon::Search => "M15.5 15.5 21 21M17 10.5a6.5 6.5 0 1 1-13 0 6.5 6.5 0 0 1 13 0z",
        Icon::Close => "M6 6l12 12M18 6 6 18",
        Icon::Arrow => "M5 12h14m-5-5 5 5-5 5",
        Icon::Terminal => "M4 5h16v14H4zM8 9l3 3-3 3m6 0h3",
        Icon::Folder => {
            "M3 19V6a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v11a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1z"
        }
        Icon::Code => "m8 6-6 6 6 6m8-12 6 6-6 6m-3-12-2 12",
        Icon::Notebook => {
            "M6 3h12a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H6zm-3 4h5m-5 5h5m-5 5h5m3-8h5m-5 4h5"
        }
        Icon::Database => {
            "M20 6a8 3 0 1 1-16 0 8 3 0 1 1 16 0zM4 6v12a8 3 0 0 0 16 0V6M4 12a8 3 0 0 0 16 0"
        }
        Icon::Sparkles => {
            "M10 4l2.1 5.9L18 12l-5.9 2.1L10 20l-2.1-5.9L2 12l5.9-2.1zM19 3v6m-3-3h6m-3 10v4m-2-2h4"
        }
        Icon::Tools => {
            "M12 3 3.5 7.5v9L12 21l8.5-4.5v-9zM3.5 7.5 12 12l8.5-4.5M12 12v9M8 5l8.5 4.5"
        }
        Icon::Tasks => "m3 6 2 2 4-4m3 2h9M3 13h5m4 0h9M3 19h5m4 0h9",
        Icon::Logo => "M4 8l5 4-5 4m8 0h8",
        Icon::Settings => {
            "M9.5 3h5l.6 2.1 2 .9 2-.8 2.5 4.3-1.5 1.5v2l1.5 1.5-2.5 4.3-2-.8-2 .9-.6 2.1h-5l-.6-2.1-2-.9-2 .8-2.5-4.3 1.5-1.5v-2L2.4 9.5l2.5-4.3 2 .8 2-.9zM15 12a3 3 0 1 0-6 0 3 3 0 1 0 6 0z"
        }
        Icon::Sliders => "M4 6h4m4 0h8M4 12h10m4 0h2M4 18h2m4 0h10M8 4v4m6 2v4m-8 2v4",
        Icon::Keyboard => "M3 6h18v12H3zM7 10h.01m3.5 0h.01m3.5 0h.01m3.5 0h.01M7 14h.01m3.5 0h7",
        Icon::Shield => "M12 3l7 3v5c0 5-3 8-7 10-4-2-7-5-7-10V6zM9 12l2 2 4-4",
        Icon::Account => {
            "M20 12a8 8 0 1 1-16 0 8 8 0 0 1 16 0zM14.5 10a2.5 2.5 0 1 1-5 0 2.5 2.5 0 0 1 5 0zM7 17c1-3 9-3 10 0"
        }
        Icon::Cloud => "M7 18a4 4 0 0 1 0-8 5 5 0 0 1 9.7 1.2A3.5 3.5 0 0 1 17 18z",
        Icon::Info => "M20 12a8 8 0 1 1-16 0 8 8 0 0 1 16 0zM12 11v5m0-8h.01",
        Icon::Chevron => "m9 6 6 6-6 6",
        Icon::ChevronLeft => "m15 6-6 6 6 6",
        Icon::Minimize => "M6 14h12",
        Icon::Maximize => "M6 6h12v12H6z",
    };
    let markup = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="{path}" stroke="white" fill="none" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round"/></svg>"#
    );
    svg(svg::Handle::from_memory(markup.into_bytes()))
        .width(size)
        .height(size)
        .style(move |_, _| svg::Style { color: Some(color) })
        .into()
}
