//! SQL 管理模块入口。管理外部数据源、SQL 编辑和查询结果。

use iced::{Element, Fill, widget::Space};

pub(crate) fn view<Message: 'static>() -> Element<'static, Message> {
    Space::new().width(Fill).height(Fill).into()
}
