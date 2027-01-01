use iced::{
    Element, Fill, Renderer, Size,
    advanced::text::{self, Paragraph},
    widget::{container, responsive, text::Wrapping},
};

use super::Message;
use crate::style::{self, MUTED, raw_text};

pub(super) fn text_width(value: &str, size: f32) -> f32 {
    let paragraph = <Renderer as text::Renderer>::Paragraph::with_text(text::Text {
        content: value,
        bounds: Size::INFINITE,
        size: iced::Pixels(size),
        line_height: style::line_height(),
        font: crate::config::typography().font(),
        align_x: text::Alignment::Left,
        align_y: iced::alignment::Vertical::Top,
        shaping: text::Shaping::Advanced,
        wrapping: Wrapping::None,
    });
    paragraph.min_width()
}

fn elide(value: &str, width: f32, size: f32) -> String {
    if text_width(value, size) <= width {
        return value.to_owned();
    }
    if text_width("…", size) > width {
        return String::new();
    }

    // Measure the shaped text, rather than count characters: CJK, emoji,
    // narrow Latin letters and the user's typeface have different widths.
    let boundaries: Vec<_> = value.char_indices().map(|(index, _)| index).collect();
    let fit = boundaries
        .partition_point(|&index| text_width(&format!("{}…", &value[..index]), size) <= width);
    format!("{}…", &value[..boundaries[fit.saturating_sub(1)]])
}

pub(super) fn filename(value: String, size: f32, muted: bool) -> Element<'static, Message> {
    responsive(move |bounds| {
        let name = raw_text(elide(&value, bounds.width, size))
            .size(size)
            .wrapping(Wrapping::None)
            .width(Fill);
        let name = if muted {
            name.style(MUTED.text_style())
        } else {
            name
        };
        container(name).width(Fill).clip(true).into()
    })
    .height(iced::Shrink)
    .into()
}

pub(super) fn size_column_width() -> f32 {
    let size = style::type_size(style::Type::Body);
    [
        "1024.0 KiB",
        "1024.0 MiB",
        "1024.0 GiB",
        "1024.0 TiB",
        "16384.0 PiB",
        "1023 B",
    ]
    .iter()
    .map(|value| text_width(value, size))
    .fold(60.0_f32, f32::max)
    .ceil()
        + 2.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fit_uses_actual_width_and_keeps_unicode_valid() {
        let value = "very-long-中文-🙂-filename.ext";
        let size = 13.0;
        assert_eq!(elide(value, text_width(value, size) + 1.0, size), value);
        let width = text_width("very-long-中…", size) + 1.0;
        let shortened = elide(value, width, size);
        assert!(shortened.ends_with('…'));
        assert!(value.starts_with(shortened.trim_end_matches('…')));
        assert!(text_width(&shortened, size) <= width);
        assert_eq!(elide(value, 0.0, size), "");
    }

    #[test]
    fn size_column_fits_value_and_unit_for_largest_supported_sizes() {
        let size = style::type_size(style::Type::Body);
        for bytes in [743_200 * 1024, 1023, 1024 * 1024 - 1, u64::MAX] {
            assert!(text_width(&super::super::readable_size(bytes), size) <= size_column_width());
        }
    }
}
