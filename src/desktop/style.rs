use iced::{
    Border, Color, Element, Font, Theme, color, font,
    widget::{button, container, svg, text, text_input},
};

pub(crate) const CANVAS: Color = color!(0x141b20);
pub(crate) const SIDEBAR: Color = color!(0x192227);
pub(crate) const PANEL: Color = color!(0x1c272d);
pub(crate) const FIELD: Color = color!(0x151e23);
pub(crate) const BORDER: Color = color!(0x304048);
pub(crate) const MUTED: Color = color!(0xa2b2b9);
pub(crate) const TEXT: Color = color!(0xe7eeed);
pub(crate) const TEAL: Color = color!(0x75d6b9);
pub(crate) const TEAL_SURFACE: Color = color!(0x233d38);
pub(crate) const RED: Color = color!(0xf09788);
pub(crate) const GOLD: Color = color!(0xdcbe84);
pub(crate) const STRONG: Font = Font {
    weight: font::Weight::Bold,
    ..Font::DEFAULT
};

pub(crate) fn input(theme: &Theme, status: text_input::Status) -> text_input::Style {
    let mut style = text_input::default(theme, status);
    style.background = FIELD.into();
    style.border = Border {
        color: if matches!(status, text_input::Status::Focused { .. }) {
            TEAL
        } else {
            BORDER
        },
        width: 1.0,
        radius: 6.0.into(),
    };
    style.placeholder = color!(0x899ca4);
    style.value = TEXT;
    style.selection = TEAL_SURFACE;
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
    painted(status, Some(TEAL), color!(0x97e9d0), color!(0x112d25))
}
pub(crate) fn secondary(_: &Theme, status: button::Status) -> button::Style {
    painted(status, Some(color!(0x26373e)), color!(0x304951), TEXT)
}
pub(crate) fn selected(_: &Theme, status: button::Status) -> button::Style {
    painted(status, Some(TEAL_SURFACE), color!(0x2c4b43), TEAL)
}
pub(crate) fn quiet(_: &Theme, status: button::Status) -> button::Style {
    painted(status, None, color!(0x27383e), MUTED)
}

#[derive(Clone, Copy)]
pub(crate) enum Icon {
    Plus,
    Server,
    Folder,
    Tag,
    Search,
    Close,
    Arrow,
    Terminal,
    Logo,
    Settings,
    Sliders,
    Keyboard,
    Shield,
    Account,
    Cloud,
    Info,
    Chevron,
    Minimize,
    Maximize,
}

pub(crate) fn icon<'a, M: 'a>(kind: Icon, color: Color, size: u32) -> Element<'a, M> {
    let path = match kind {
        Icon::Plus => "M12 5v14M5 12h14",
        Icon::Server => "M4 3h16v7H4zM4 14h16v7H4zM8 7h.01M8 18h.01M13 7h4M13 18h4",
        Icon::Folder => "M3 6h7l2 2h9v11H3z",
        Icon::Tag => "M3 4h8l10 10-7 7L3 10zM7.5 8h.01",
        Icon::Search => "M15.5 15.5 21 21M17 10.5a6.5 6.5 0 1 1-13 0 6.5 6.5 0 0 1 13 0z",
        Icon::Close => "M6 6l12 12M18 6 6 18",
        Icon::Arrow => "M5 12h14m-5-5 5 5-5 5",
        Icon::Terminal => "M4 5h16v14H4zM8 9l3 3-3 3m6 0h3",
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
