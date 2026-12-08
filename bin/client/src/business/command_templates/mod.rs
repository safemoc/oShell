//! 命令模板模块入口。管理可复用的命令、参数和执行前预览。

use iced::{Element, Fill, widget::Space};

pub(crate) fn view<Message: 'static>() -> Element<'static, Message> {
    Space::new().width(Fill).height(Fill).into()
}
