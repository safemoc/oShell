use crate::style::control::animated as animated_button;
use iced::{
    Element, Fill,
    widget::{Space, checkbox, column, container, opaque, row},
};

use super::Message;
use crate::{
    config::MultilinePaste,
    style::{PANEL, SCRIM, caption, card, heading, primary, quiet, surface, ui_text},
    system::credentials::Secret,
};

pub(super) fn decision(text: &str, policy: MultilinePaste) -> MultilinePaste {
    // CRLF, LF and bare CR can all submit a shell command, even at EOF.
    if text.contains(['\r', '\n']) {
        policy
    } else {
        MultilinePaste::Allow
    }
}

pub(super) struct Pending {
    pub(super) id: u64,
    pub(super) text: Secret,
    pub(super) remember: bool,
}

impl Pending {
    pub(super) fn view(&self) -> Element<'_, Message> {
        let footer = row![
            Space::new().width(Fill),
            animated_button(ui_text("取消"))
                .style(quiet)
                .padding([8, 12])
                .on_press(Message::ResolvePaste(false)),
            animated_button(ui_text("粘贴"))
                .style(primary)
                .padding([8, 13])
                .on_press(Message::ResolvePaste(true)),
        ]
        .spacing(7);
        let panel = container(
            column![
                heading("粘贴多行内容？"),
                caption("剪贴板含有换行。粘贴可能立即执行命令，请确认内容来自可信来源。"),
                checkbox(self.remember)
                    .label("记住我的选择")
                    .on_toggle(Message::RememberPaste),
                footer,
            ]
            .spacing(17),
        )
        .padding(19)
        .width(Fill)
        .max_width(490)
        .style(|theme| card(theme, PANEL, 11));
        opaque(
            container(panel)
                .center(Fill)
                .padding(16)
                .style(|theme| surface(theme, SCRIM, 0)),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guards_every_line_break_including_trailing_crlf() {
        use MultilinePaste::*;
        for ending in ["\n", "\r", "\r\n"] {
            for policy in [Allow, Deny, Ask] {
                assert_eq!(decision(&format!("x{ending}"), policy), policy);
                assert_eq!(decision(&format!("x{ending}y"), policy), policy);
                assert_eq!(decision(ending, policy), policy);
                assert_eq!(decision("x", policy), Allow);
            }
        }
    }
}
