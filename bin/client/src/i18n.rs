use std::{
    collections::HashMap,
    sync::{
        OnceLock,
        atomic::{AtomicU8, Ordering},
    },
};

use serde::{Deserialize, Serialize};

mod catalog;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Language {
    #[default]
    Chinese,
    English,
}

impl Language {
    pub(crate) const ALL: [Self; 2] = [Self::Chinese, Self::English];

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Chinese => "简体中文",
            Self::English => "English",
        }
    }

    fn index(self) -> u8 {
        match self {
            Self::Chinese => 0,
            Self::English => 1,
        }
    }
}

static CURRENT: AtomicU8 = AtomicU8::new(0);

pub(crate) fn language() -> Language {
    match CURRENT.load(Ordering::Relaxed) {
        1 => Language::English,
        _ => Language::Chinese,
    }
}

pub(crate) fn set_language(language: Language) {
    CURRENT.store(language.index(), Ordering::Relaxed);
}

fn dictionary() -> &'static HashMap<&'static str, &'static str> {
    static DICTIONARY: OnceLock<HashMap<&'static str, &'static str>> = OnceLock::new();
    DICTIONARY.get_or_init(|| catalog::STRINGS.iter().copied().collect())
}

fn templates() -> &'static [Template] {
    static TEMPLATES: OnceLock<Vec<Template>> = OnceLock::new();
    TEMPLATES.get_or_init(|| {
        catalog::STRINGS
            .iter()
            .filter_map(|&(zh, en)| Template::new(zh, en))
            .collect()
    })
}

struct Template {
    source: Vec<&'static str>,
    target: Vec<&'static str>,
}

impl Template {
    fn new(source: &'static str, target: &'static str) -> Option<Self> {
        let source = split_template(source)?;
        let target = split_template(target)?;
        (source.len() == target.len() && source.len() > 1).then_some(Self { source, target })
    }

    fn translate(&self, text: &str) -> Option<String> {
        let parts = &self.source;
        let first = parts.first()?;
        let last = parts.last()?;
        if !text.starts_with(first) || !text.ends_with(last) {
            return None;
        }
        let mut captures = Vec::with_capacity(parts.len() - 1);
        let mut rest = &text[first.len()..text.len() - last.len()];
        for (index, next) in parts.iter().enumerate().skip(1) {
            if index + 1 == parts.len() {
                captures.push(rest);
                rest = "";
            } else {
                let position = rest.find(next)?;
                captures.push(&rest[..position]);
                rest = &rest[position + next.len()..];
            }
        }
        let mut output = String::new();
        for (index, part) in self.target.iter().enumerate() {
            output.push_str(part);
            if let Some(capture) = captures.get(index) {
                output.push_str(capture);
            }
        }
        Some(output)
    }
}

fn split_template(text: &'static str) -> Option<Vec<&'static str>> {
    if text.contains("{{") || text.contains("}}") {
        return None;
    }
    let mut parts = Vec::new();
    let mut start = 0;
    let mut found = false;
    while let Some(relative) = text[start..].find('{') {
        let open = start + relative;
        let close = text[open + 1..].find('}')? + open + 1;
        let placeholder = &text[open + 1..close];
        if !placeholder.is_empty()
            && !placeholder
                .chars()
                .all(|ch| ch.is_alphanumeric() || ch == '_' || ch == ':' || ch == '.')
        {
            return None;
        }
        parts.push(&text[start..open]);
        start = close + 1;
        found = true;
    }
    if !found {
        return None;
    }
    parts.push(&text[start..]);
    Some(parts)
}

pub(crate) fn english(text: &str) -> Option<&'static str> {
    dictionary().get(text).copied()
}

pub(crate) fn translate(language: Language, text: &str) -> String {
    if language == Language::Chinese || text.is_empty() {
        return text.to_owned();
    }
    if let Some(english) = english(text) {
        return english.to_owned();
    }
    if let Some(translated) = templates()
        .iter()
        .find_map(|template| template.translate(text))
    {
        return translated;
    }
    text.to_owned()
}

pub(crate) fn localize(text: &str) -> String {
    translate(language(), text)
}

pub(crate) fn search_terms(text: &str) -> String {
    match english(text) {
        Some(english) if english != text => format!("{text} {english}"),
        _ => text.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chinese_keeps_source_text() {
        assert_eq!(translate(Language::Chinese, "取消"), "取消");
    }

    #[test]
    fn english_uses_catalog_and_templates() {
        assert_eq!(translate(Language::English, "取消"), "Cancel");
        assert_eq!(
            translate(Language::English, "确定删除选中的 3 台主机吗？"),
            "Delete the selected 3 host(s)?"
        );
    }

    #[test]
    fn catalog_keys_are_unique() {
        let mut keys = std::collections::HashSet::new();
        for (key, _) in catalog::STRINGS {
            assert!(keys.insert(*key), "duplicate translation key: {key}");
        }
    }

    #[test]
    fn search_terms_include_both_languages() {
        let terms = search_terms("取消");
        assert!(terms.contains("取消"));
        assert!(terms.contains("Cancel"));
    }
}
