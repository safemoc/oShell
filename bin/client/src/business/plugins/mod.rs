//! 插件模块入口。管理插件列表、启用状态和可用的扩展入口。

use iced::{Element, Fill, widget::Space};

pub(crate) fn view<Message: 'static>() -> Element<'static, Message> {
    Space::new().width(Fill).height(Fill).into()
}
