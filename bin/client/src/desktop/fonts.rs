use std::{mem, sync::Arc};

use iced::advanced::graphics::text::{
    cosmic_text::{
        Fallback, FontSystem, PlatformFallback,
        fontdb::{Database, Family, ID, Query, Source, Style, Weight},
    },
    font_system,
};
use unicode_script::Script;

use crate::config::{DEFAULT_CJK_FAMILY, DEFAULT_LATIN_FAMILY};

const BUNDLED: &[&[u8]] = &[
    include_bytes!("../../assets/fonts/JetBrainsMono-Regular.ttf"),
    include_bytes!("../../assets/fonts/JetBrainsMono-SemiBold.ttf"),
    include_bytes!("../../assets/fonts/JetBrainsMono-Bold.ttf"),
    include_bytes!("../../assets/fonts/JetBrainsMono-Italic.ttf"),
    include_bytes!("../../assets/fonts/JetBrainsMono-BoldItalic.ttf"),
    include_bytes!("../../assets/fonts/NotoSansCJKsc-VF.ttf"),
];

struct ChineseFallback {
    han: Vec<&'static str>,
    common: Vec<&'static str>,
}

impl Fallback for ChineseFallback {
    fn common_fallback(&self) -> &[&'static str] {
        &self.common
    }

    fn forbidden_fallback(&self) -> &[&'static str] {
        PlatformFallback.forbidden_fallback()
    }

    fn script_fallback(&self, script: Script, locale: &str) -> &[&'static str] {
        if script == Script::Han {
            &self.han
        } else {
            PlatformFallback.script_fallback(script, locale)
        }
    }
}

pub(super) fn configure(chinese_family: &'static str) {
    let mut han = vec![chinese_family];
    if chinese_family != DEFAULT_CJK_FAMILY {
        han.push(DEFAULT_CJK_FAMILY);
    }

    let mut fonts = font_system().write().expect("font system lock");
    let raw = fonts.raw();
    let mut database = mem::take(raw.db_mut());
    load_bundled_fonts(&mut database);
    for &family in &han {
        register_missing_styles(&mut database, family);
    }

    let common = han
        .iter()
        .chain(PlatformFallback.common_fallback())
        .copied()
        .collect();
    *raw = FontSystem::new_with_locale_and_db_and_fallback(
        raw.locale().to_owned(),
        database,
        ChineseFallback { han, common },
    );
}

fn load_bundled_fonts(database: &mut Database) {
    // Use the bundled releases even when the same families are installed.
    let system_faces = database
        .faces()
        .filter(|face| {
            face.families
                .iter()
                .any(|(name, _)| name == DEFAULT_CJK_FAMILY || name == DEFAULT_LATIN_FAMILY)
        })
        .map(|face| face.id)
        .collect::<Vec<_>>();
    for id in system_faces {
        database.remove_face(id);
    }
    for &bytes in BUNDLED {
        database.load_font_source(Source::Binary(Arc::new(bytes)));
    }
}

fn register_missing_styles(database: &mut Database, family: &str) {
    // Cosmic Text's fallback matches exact weights and styles. Reuse the
    // closest face when a Chinese family lacks a requested weight or style.
    let styles = [
        (Weight::NORMAL, Style::Normal),
        (Weight::SEMIBOLD, Style::Normal),
        (Weight::BOLD, Style::Normal),
        (Weight::NORMAL, Style::Italic),
        (Weight::BOLD, Style::Italic),
    ];
    let missing_faces = styles.into_iter().filter_map(|(weight, style)| {
        let query = Query {
            families: &[Family::Name(family)],
            weight,
            style,
            ..Query::default()
        };
        let face = database.face(database.query(&query)?)?;
        if face.weight == weight && face.style == style {
            return None;
        }

        let mut face = face.clone();
        face.id = ID::dummy();
        face.weight = weight;
        face.style = style;
        Some(face)
    });
    for face in missing_faces.collect::<Vec<_>>() {
        database.push_face_info(face);
    }
}

#[cfg(test)]
mod tests {
    use iced::advanced::graphics::text::cosmic_text::{Attrs, Buffer, Metrics, Shaping};

    use super::*;

    #[test]
    fn mixed_text_uses_bundled_fonts() {
        configure(DEFAULT_CJK_FAMILY);
        let mut fonts = font_system().write().unwrap();
        let raw = fonts.raw();
        let text = "SSH 123主机，配置。";

        for (weight, style) in [
            (Weight::NORMAL, Style::Normal),
            (Weight::SEMIBOLD, Style::Normal),
            (Weight::BOLD, Style::Normal),
            (Weight::NORMAL, Style::Italic),
            (Weight::BOLD, Style::Italic),
        ] {
            let mut buffer = Buffer::new(raw, Metrics::new(13.0, 15.6));
            let attrs = Attrs::new()
                .family(Family::Name(DEFAULT_LATIN_FAMILY))
                .weight(weight)
                .style(style);
            buffer.set_text(raw, text, &attrs, Shaping::Advanced, None);
            for glyph in buffer.layout_runs().next().unwrap().glyphs {
                let character = &text[glyph.start..glyph.end];
                let face = raw.db().face(glyph.font_id).unwrap();
                let expected = if character.is_ascii() {
                    DEFAULT_LATIN_FAMILY
                } else {
                    DEFAULT_CJK_FAMILY
                };
                assert_ne!(glyph.glyph_id, 0, "missing glyph for {character}");
                assert!(matches!(face.source, Source::Binary(_)));
                assert!(face.families.iter().any(|(name, _)| name == expected));
            }
        }
    }
}
