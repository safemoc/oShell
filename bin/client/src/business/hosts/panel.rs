use iced::Element;

use super::Message;
use crate::style::{HOSTS_PANEL, panel};

pub(super) fn view(content: Element<'_, Message>) -> Element<'_, Message> {
    panel::continuous(content, HOSTS_PANEL)
}
