use crate::style::control::animated as animated_button;
use iced::{
    Element, Fill,
    widget::{Space, column, container, opaque, row, text},
};

use crate::{
    style::{
        ACCENT, FIELD, PANEL, SCRIM, caption, card, heading, input, primary, quiet, surface,
        ui_input, ui_text,
    },
    system::{
        credentials::Secret,
        ssh::{Prompt, PromptKind},
    },
};

pub(super) struct Pending {
    prompt: Prompt,
    input: Secret,
}

impl Pending {
    pub(super) fn new(prompt: Prompt) -> Self {
        Self {
            prompt,
            input: Secret::default(),
        }
    }

    pub(super) fn requires_input(&self) -> bool {
        matches!(self.prompt.kind, PromptKind::Input { .. })
    }

    pub(super) fn edit(&mut self, input: Secret) {
        self.input = input;
    }

    pub(super) fn can_confirm(&self) -> bool {
        match self.prompt.kind {
            PromptKind::HostKey { .. } => true,
            PromptKind::Input { password, .. } => {
                self.input.valid() && (!password || !self.input.expose().is_empty())
            }
        }
    }

    pub(super) fn password(&self) -> Option<&Secret> {
        matches!(self.prompt.kind, PromptKind::Input { password: true, .. }).then_some(&self.input)
    }

    pub(super) fn confirm(self) -> bool {
        let value = match self.prompt.kind {
            PromptKind::HostKey { fingerprint, .. } => Secret::new(fingerprint),
            PromptKind::Input { .. } => self.input,
        };
        self.prompt.reply.send(value).is_ok()
    }

    pub(super) fn view<'a, Message: Clone + 'a>(
        &'a self,
        host: &'a str,
        input_id: &'static str,
        edit: impl Fn(Secret) -> Message + 'a,
        confirm: Message,
        cancel: Message,
    ) -> Element<'a, Message> {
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
                    ui_text(server).wrapping(text::Wrapping::WordOrGlyph),
                    container(
                        column![
                            caption(algorithm),
                            ui_text(fingerprint)
                                .style(ACCENT.text_style())
                                .wrapping(text::Wrapping::WordOrGlyph)
                        ]
                        .spacing(6)
                    )
                    .padding(11)
                    .width(Fill)
                    .style(|theme| card(theme, FIELD, 7)),
                ]
                .spacing(13),
            ),
            PromptKind::Input { text: prompt, .. } => (
                "SSH 认证",
                "继续",
                column![
                    ui_text(host).wrapping(text::Wrapping::WordOrGlyph),
                    caption(prompt).wrapping(text::Wrapping::WordOrGlyph),
                    ui_input("输入密码或认证回答", self.input.expose())
                        .id(input_id)
                        .secure(true)
                        .padding(10)
                        .style(input)
                        .on_input(move |value| edit(Secret::new(value)))
                        .on_submit_maybe(self.can_confirm().then(|| confirm.clone())),
                ]
                .spacing(11),
            ),
        };
        let footer = row![
            Space::new().width(Fill),
            animated_button(ui_text("取消"))
                .style(quiet)
                .padding([8, 12])
                .on_press(cancel),
            animated_button(ui_text(action))
                .style(primary)
                .padding([8, 13])
                .on_press_maybe(self.can_confirm().then_some(confirm)),
        ]
        .spacing(7);
        let panel = container(column![heading(title), detail, footer].spacing(17))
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
