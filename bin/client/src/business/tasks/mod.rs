//! 运行任务模块入口。统一展示文件传输、命令执行等操作的进度和结果。

use iced::{Element, Fill, widget::Space};

pub(crate) fn view<Message: 'static>() -> Element<'static, Message> {
    Space::new().width(Fill).height(Fill).into()
}
