//! AI 助手模块入口。管理助手面板、会话和用户主动提供的工作区上下文。

use iced::{Element, Fill, widget::Space};

pub(crate) fn view<Message: 'static>() -> Element<'static, Message> {
    Space::new().width(Fill).height(Fill).into()
}
