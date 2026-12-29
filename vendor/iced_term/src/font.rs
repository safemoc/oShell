use crate::settings::FontSettings;
use iced::{Font, Size};
use iced_core::{
    alignment::Vertical,
    text::{Alignment, LineHeight, Paragraph, Shaping as TextShaping},
    Text,
};
use iced_graphics::text::paragraph;

#[derive(Debug, Clone)]
pub struct TermFont {
    pub(crate) size: f32,
    pub(crate) font_type: Font,
    pub(crate) scale_factor: f32,
    pub(crate) measure: Size<f32>,
}

impl TermFont {
    pub fn new(settings: FontSettings) -> Self {
        Self {
            size: settings.size,
            font_type: settings.font_type,
            scale_factor: settings.scale_factor,
            measure: font_measure(
                settings.size,
                settings.scale_factor,
                settings.font_type,
            ),
        }
    }

    pub fn sync(&mut self) {
        self.measure =
            font_measure(self.size, self.scale_factor, self.font_type)
    }
}

fn font_measure(
    font_size: f32,
    scale_factor: f32,
    font_type: Font,
) -> Size<f32> {
    let paragraph = paragraph::Paragraph::with_text(Text {
        content: "m",
        font: font_type,
        size: iced_core::Pixels(font_size),
        align_y: Vertical::Center,
        align_x: Alignment::Center,
        shaping: TextShaping::Advanced,
        line_height: LineHeight::Relative(scale_factor),
        bounds: Size::INFINITE,
        wrapping: iced_core::text::Wrapping::Glyph,
    });

    // The PTY accepts integer cell dimensions. Leave enough room for the glyph
    // instead of truncating its advance and crowding neighboring characters.
    let bounds = paragraph.min_bounds();
    Size::new(
        bounds.width.ceil().clamp(1.0, f32::from(u16::MAX)),
        bounds.height.ceil().clamp(1.0, f32::from(u16::MAX)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fractional_font_metrics_fit_the_integer_pty_grid() {
        let font = TermFont::new(FontSettings {
            size: 13.0,
            scale_factor: 1.2,
            ..FontSettings::default()
        });

        assert!(font.measure.width >= 1.0);
        assert!(font.measure.height >= 13.0 * 1.2);
        assert_eq!(font.measure.width.fract(), 0.0);
        assert_eq!(font.measure.height.fract(), 0.0);
    }
}
