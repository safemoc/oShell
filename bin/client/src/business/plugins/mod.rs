//! 本地文本工具。输入和结果只驻留当前进程。

use base64::{Engine, engine::general_purpose::STANDARD};
use iced::{
    Element, Fill, Shrink, Task,
    widget::{column, container, row, text_editor},
};
use sha2::{Digest, Sha256};

use crate::style::control::button;
use crate::style::{self, caption, ui_text};

#[derive(Debug, Clone, Copy)]
pub(crate) enum Operation {
    JsonPretty,
    JsonCompact,
    Encode,
    Decode,
    Hash,
}

#[derive(Debug, Clone)]
pub(crate) enum Message {
    Input(text_editor::Action),
    Output(text_editor::Action),
    Run(Operation),
    Copy,
    Clear,
}

#[derive(Default)]
pub(crate) struct Tools {
    input: text_editor::Content,
    output: text_editor::Content,
    result: Option<Result<String, String>>,
}

impl Tools {
    pub(crate) fn update(&mut self, msg: Message) -> Task<Message> {
        match msg {
            Message::Input(action) => {
                let edit = action.is_edit();
                self.input.perform(action);
                if edit {
                    self.output = text_editor::Content::new();
                    self.result = None;
                }
            }
            Message::Output(action) if !action.is_edit() => self.output.perform(action),
            Message::Output(_) => {}
            Message::Run(op) => {
                let value = self.input.text();
                self.result = Some(transform(op, &value));
                self.output = self
                    .result
                    .as_ref()
                    .and_then(|r| r.as_ref().ok())
                    .map_or_else(text_editor::Content::new, |s| {
                        text_editor::Content::with_text(s)
                    });
            }
            Message::Copy => {
                if let Some(Ok(value)) = &self.result {
                    return iced::clipboard::write(value.clone());
                }
            }
            Message::Clear => *self = Self::default(),
        }
        Task::none()
    }

    pub(crate) fn view(&self) -> Element<'_, Message> {
        let label_button = |label| button(container(ui_text(label)).center(Shrink)).padding([4, 8]);
        let action = |label, op| label_button(label).on_press(Message::Run(op));
        let actions = iced::widget::Row::with_children(vec![
            action("格式化 JSON", Operation::JsonPretty).into(),
            action("压缩 JSON", Operation::JsonCompact).into(),
            action("Base64 编码", Operation::Encode).into(),
            action("Base64 解码", Operation::Decode).into(),
            action("SHA-256", Operation::Hash).into(),
            label_button("清空").on_press(Message::Clear).into(),
        ])
        .spacing(6)
        .align_y(iced::Center)
        .wrap();
        let notice = match &self.result {
            Some(Err(err)) => err.as_str(),
            Some(Ok(_)) => "转换完成",
            None => "输入不会上传，也不会随应用保存。",
        };
        let editor = |content, placeholder, on_action: fn(text_editor::Action) -> Message| {
            text_editor(content)
                .placeholder(crate::i18n::localize(placeholder))
                .height(Fill)
                .padding(8)
                .on_action(on_action)
        };
        let copy = label_button("复制结果")
            .on_press_maybe(matches!(self.result, Some(Ok(_))).then_some(Message::Copy));
        let main = column![
            style::panel::navigation_header(style::section_heading("工具"), false),
            actions,
            row![
                column![
                    caption("输入"),
                    editor(&self.input, "粘贴或输入文本", Message::Input)
                ]
                .spacing(6)
                .width(Fill),
                column![
                    caption("结果"),
                    editor(&self.output, "转换结果", Message::Output)
                ]
                .spacing(6)
                .width(Fill),
            ]
            .spacing(8)
            .height(Fill),
            row![caption(notice).width(Fill), copy]
                .align_y(iced::Center)
                .spacing(6),
        ]
        .spacing(style::panel::PAGE_GAP)
        .width(Fill)
        .height(Fill);
        style::panel::workspace(row![style::panel::continuous(
            container(main).padding(style::panel::NAV_INSET).into(),
            style::HOSTS_PANEL
        )])
    }
}

fn transform(op: Operation, input: &str) -> Result<String, String> {
    match op {
        Operation::JsonPretty | Operation::JsonCompact => {
            let value: serde_json::Value = serde_json::from_str(input)
                .map_err(|e| format!("JSON 无效：第 {} 行、第 {} 列。", e.line(), e.column()))?;
            if matches!(op, Operation::JsonPretty) {
                serde_json::to_string_pretty(&value)
            } else {
                serde_json::to_string(&value)
            }
            .map_err(|_| "无法生成 JSON。".into())
        }
        Operation::Encode => Ok(STANDARD.encode(input)),
        Operation::Decode => {
            let input: String = input.chars().filter(|c| !c.is_ascii_whitespace()).collect();
            let bytes = STANDARD
                .decode(input)
                .map_err(|_| "Base64 输入无效。".to_owned())?;
            String::from_utf8(bytes).map_err(|_| "解码结果不是 UTF-8 文本。".to_owned())
        }
        Operation::Hash => Ok(format!("{:x}", Sha256::digest(input.as_bytes()))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn json_formats_and_reports_bad_input() {
        assert_eq!(
            transform(Operation::JsonPretty, r#"{"a":[1]}"#).unwrap(),
            "{\n  \"a\": [\n    1\n  ]\n}"
        );
        assert_eq!(
            transform(Operation::JsonCompact, "  [ 1, 2 ]  ").unwrap(),
            "[1,2]"
        );
        assert!(transform(Operation::JsonCompact, "{\n} trailing").is_err());
    }
    #[test]
    fn base64_round_trips_unicode_and_rejects_nontext() {
        let encoded = transform(Operation::Encode, "你好\n").unwrap();
        assert_eq!(
            transform(Operation::Decode, &format!(" \n{encoded} ")).unwrap(),
            "你好\n"
        );
        assert!(transform(Operation::Decode, "/w==").is_err());
        assert!(transform(Operation::Decode, "?!").is_err());
    }
    #[test]
    fn sha_matches_known_vector() {
        assert_eq!(
            transform(Operation::Hash, "abc").unwrap(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
}
