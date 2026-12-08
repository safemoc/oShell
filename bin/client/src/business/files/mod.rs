//! 文件管理模块入口。提供本地与远程目录浏览、文件操作及传输交互。

use iced::{Element, Fill, widget::Space};

pub(crate) fn view<Message: 'static>() -> Element<'static, Message> {
    Space::new().width(Fill).height(Fill).into()
}
