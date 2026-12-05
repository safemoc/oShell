use iced::{
    Color, Element, Fill, color,
    widget::{Space, button, column, container, opaque, row, text, text_input},
};

use super::{
    Message,
    askpass::{Prompt, PromptKind},
    style::{FIELD, PANEL, TEAL, caption, card, heading, input, primary, quiet, surface},
};
use crate::hosts::credentials::Secret;

pub(super) const INPUT_ID: &str = "ssh-auth-prompt";

pub(super) struct Pending {
    pub(super) session: u64,
    pub(super) host: String,
    pub(super) prompt: Prompt,
    pub(super) input: Secret,
}

impl Pending {
    pub(super) fn view(&self) -> Element<'_, Message> {
        let (title, action, detail) = match &self.prompt.kind {
            PromptKind::HostKey {
                algorithm,
                fingerprint,
                server,
            } => (
                "信任 SSH 主机？",
                "信任主机",
                column![
                    caption("首次连接。请核对服务器指纹后确认。"),
                    text(server).size(14).wrapping(text::Wrapping::WordOrGlyph),
                    container(
                        column![
                            caption(algorithm),
                            text(fingerprint)
                                .font(iced::Font::MONOSPACE)
                                .size(13)
                                .color(TEAL)
                                .wrapping(text::Wrapping::WordOrGlyph)
                        ]
                        .spacing(6)
                    )
                    .padding(11)
                    .width(Fill)
                    .style(|_| card(FIELD, 7)),
                ]
                .spacing(13),
            ),
            PromptKind::Input(prompt) => (
                "SSH 认证",
                "继续",
                column![
                    text(self.host.as_str())
                        .size(14)
                        .wrapping(text::Wrapping::WordOrGlyph),
                    caption(prompt).wrapping(text::Wrapping::WordOrGlyph),
                    text_input("输入密码或认证回答", self.input.expose())
                        .id(INPUT_ID)
                        .secure(true)
                        .padding(10)
                        .style(input)
                        .on_input(|value| Message::EditSshInput(Secret::new(value)))
                        .on_submit_maybe(self.input.valid().then_some(Message::ConfirmSshPrompt)),
                ]
                .spacing(11),
            ),
        };
        let footer = row![
            Space::new().width(Fill),
            button(text("取消").size(13))
                .style(quiet)
                .padding([8, 12])
                .on_press(Message::CancelSshPrompt),
            button(text(action).size(13))
                .style(primary)
                .padding([8, 13])
                .on_press_maybe(self.input.valid().then_some(Message::ConfirmSshPrompt)),
        ]
        .spacing(7);
        let panel = container(column![heading(title, 21), detail, footer].spacing(17))
            .padding(19)
            .width(Fill)
            .max_width(490)
            .style(|_| card(PANEL, 11));
        opaque(container(panel).center(Fill).padding(16).style(|_| {
            surface(
                Color {
                    a: 0.73,
                    ..color!(0x090e12)
                },
                0,
            )
        }))
    }
}
