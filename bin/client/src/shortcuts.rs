use iced::keyboard::{Modifiers, key::Named};
use iced_term::{KeyChord, ShortcutKey, TerminalShortcuts};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Action {
    Search,
    Copy,
    Paste,
    Dismiss,
}

impl Action {
    pub(crate) const ALL: [Self; 4] = [Self::Search, Self::Copy, Self::Paste, Self::Dismiss];

    pub(crate) fn title(self) -> &'static str {
        match self {
            Self::Search => "搜索当前页面",
            Self::Copy => "复制终端选区",
            Self::Paste => "粘贴到终端",
            Self::Dismiss => "关闭弹层或补全",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub(crate) struct Bindings {
    search: String,
    copy: String,
    paste: String,
    dismiss: String,
}

impl Default for Bindings {
    fn default() -> Self {
        let primary = if cfg!(target_os = "macos") {
            "Cmd"
        } else {
            "Ctrl"
        };
        Self {
            search: format!("{primary}+K"),
            copy: format!("{primary}+C"),
            paste: format!("{primary}+V"),
            dismiss: "Esc".into(),
        }
    }
}

impl Bindings {
    pub(crate) fn text(&self, action: Action) -> &str {
        match action {
            Action::Search => &self.search,
            Action::Copy => &self.copy,
            Action::Paste => &self.paste,
            Action::Dismiss => &self.dismiss,
        }
    }

    pub(crate) fn change(&mut self, action: Action, text: String) {
        let slot = match action {
            Action::Search => &mut self.search,
            Action::Copy => &mut self.copy,
            Action::Paste => &mut self.paste,
            Action::Dismiss => &mut self.dismiss,
        };
        *slot = text;
    }

    pub(crate) fn chord(&self, action: Action) -> KeyChord {
        parse(self.text(action), action).expect("saved bindings were validated")
    }

    pub(crate) fn terminal(&self) -> TerminalShortcuts {
        TerminalShortcuts {
            copy: self.chord(Action::Copy),
            paste: self.chord(Action::Paste),
            dismiss: self.chord(Action::Dismiss),
        }
    }

    pub(crate) fn validated(&self) -> Result<Self, String> {
        let mut seen = Vec::new();
        let mut result = self.clone();
        let primary = if cfg!(target_os = "macos") {
            Modifiers::LOGO
        } else {
            Modifiers::CTRL
        };
        for action in Action::ALL {
            let chord = parse(self.text(action), action)
                .map_err(|reason| format!("{}：{reason}", action.title()))?;
            let mut chords = vec![chord];
            let is_clipboard_default = matches!(
                (action, chord.key),
                (Action::Copy, ShortcutKey::Letter(b'C'))
                    | (Action::Paste, ShortcutKey::Letter(b'V'))
            );
            if is_clipboard_default && chord.modifiers == primary {
                chords.push(KeyChord {
                    modifiers: primary | Modifiers::SHIFT,
                    ..chord
                });
            }
            for key in chords {
                if seen.contains(&key) {
                    return Err(format!("{}的组合键与其他快捷键重复。", action.title()));
                }
                seen.push(key);
            }
            result.change(action, format_chord(chord));
        }
        Ok(result)
    }
}

fn parse(input: &str, action: Action) -> Result<KeyChord, &'static str> {
    if input.len() > 64 {
        return Err("组合键过长。");
    }
    let mut modifiers = Modifiers::empty();
    let mut parts = input.split('+').map(str::trim).peekable();
    while let Some(part) = parts.next() {
        let name = part.to_ascii_lowercase();
        if parts.peek().is_some() {
            let flag = match name.as_str() {
                "control" | "ctrl" => Modifiers::CTRL,
                "shift" => Modifiers::SHIFT,
                "alt" | "option" => Modifiers::ALT,
                "cmd" | "command" | "super" | "win" | "meta" => Modifiers::LOGO,
                _ => return Err("修饰键可用 Ctrl、Alt、Shift、Cmd 或 Super。"),
            };
            if modifiers.contains(flag) {
                return Err("修饰键不能重复。");
            }
            modifiers.insert(flag);
            continue;
        }
        let key = match name.as_str() {
            "escape" | "esc" => ShortcutKey::Named(Named::Escape),
            _ => {
                let [key] = name.as_bytes() else {
                    return Err("主键用 A-Z、0-9 或 Esc。");
                };
                if !key.is_ascii_alphanumeric() {
                    return Err("主键用 A-Z、0-9 或 Esc。");
                }
                ShortcutKey::Letter(key.to_ascii_uppercase())
            }
        };
        if (key == ShortcutKey::Named(Named::Escape) && action != Action::Dismiss)
            || (!modifiers.intersects(Modifiers::CTRL | Modifiers::ALT | Modifiers::LOGO)
                && !(action == Action::Dismiss && key == ShortcutKey::Named(Named::Escape)))
        {
            return Err("请加入 Ctrl、Alt、Cmd 或 Super；只有关闭弹层可单用 Esc。");
        }
        if key == ShortcutKey::Letter(b'C')
            && modifiers == Modifiers::CTRL
            && action != Action::Copy
        {
            return Err("Ctrl+C 保留给终端中断与复制。");
        }
        return Ok(KeyChord { key, modifiers });
    }
    Err("请输入组合键。")
}

fn format_chord(chord: KeyChord) -> String {
    let mut parts = Vec::new();
    for (modifier, label) in [
        (Modifiers::CTRL, "Ctrl"),
        (Modifiers::ALT, "Alt"),
        (Modifiers::SHIFT, "Shift"),
        (
            Modifiers::LOGO,
            if cfg!(target_os = "macos") {
                "Cmd"
            } else {
                "Super"
            },
        ),
    ] {
        if chord.modifiers.contains(modifier) {
            parts.push(label);
        }
    }
    let key = match chord.key {
        ShortcutKey::Letter(letter) => char::from(letter).to_string(),
        ShortcutKey::Named(_) => "Esc".into(),
    };
    parts.push(&key);
    parts.join("+")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_duplicates_unsafe_keys_and_default_shift_alias_collisions() {
        let mut keys = Bindings::default();
        let copy = keys.text(Action::Copy).to_owned();
        keys.change(Action::Search, copy.clone());
        assert!(keys.validated().is_err());
        keys.change(Action::Search, copy.replace('+', "+Shift+"));
        assert!(keys.validated().is_err());
        keys.change(Action::Search, "Ctrl+C".into());
        assert!(keys.validated().is_err());
        keys.change(Action::Search, "K".into());
        assert!(keys.validated().is_err());
    }

    #[test]
    fn valid_edits_match_case_insensitively_and_allow_custom_dismiss() {
        let mut keys = Bindings::default();
        keys.change(Action::Search, "control + shift + p".into());
        keys.change(Action::Dismiss, "Alt+Esc".into());
        let keys = keys.validated().unwrap();
        assert_eq!(keys.text(Action::Search), "Ctrl+Shift+P");
        assert!(keys.chord(Action::Search).matches(
            &iced::keyboard::Key::Character("p".into()),
            Modifiers::CTRL | Modifiers::SHIFT
        ));
        assert_eq!(keys.chord(Action::Dismiss).modifiers, Modifiers::ALT);
    }
}
