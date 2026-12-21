//! 快速打开：统一检索主机、笔记、命令库和设置，并跳转到对应模块。
use iced::{
    Element, Fill, Length, Task,
    widget::{button, column, container, opaque, operation, row, scrollable, text_input},
};

use crate::{config, style};

const INPUT_ID: &str = "quick-open-input";

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub(crate) enum Kind {
    Host(i64),
    Note(usize),
    Command(usize),
    Settings(u8),
}

#[derive(Debug, Clone)]
pub(crate) struct Item {
    pub(crate) kind: Kind,
    pub(crate) section: &'static str,
    pub(crate) title: String,
    pub(crate) detail: String,
}

#[derive(Debug, Clone)]
pub(crate) enum Message {
    Query(String),
    Submit,
    Pick(Item),
}

pub(crate) struct Search {
    open: bool,
    query: String,
}

impl Default for Search {
    fn default() -> Self {
        Self {
            open: false,
            query: String::new(),
        }
    }
}

impl Search {
    pub(crate) fn is_open(&self) -> bool {
        self.open
    }

    pub(crate) fn open(&mut self) -> Task<Message> {
        self.open = true;
        self.query.clear();
        operation::focus(INPUT_ID)
    }

    pub(crate) fn close(&mut self) {
        self.open = false;
        self.query.clear();
    }

    pub(crate) fn set_query(&mut self, query: String) {
        self.query = query;
    }

    fn matches<'a>(&'a self, items: &'a [Item]) -> Vec<&'a Item> {
        let query = self.query.trim().to_lowercase();
        items
            .iter()
            .filter(|item| {
                query.is_empty()
                    || [item.title.as_str(), item.detail.as_str(), item.section]
                        .into_iter()
                        .any(|value| {
                            crate::i18n::search_terms(value)
                                .to_lowercase()
                                .contains(&query)
                        })
            })
            .take(40)
            .collect()
    }

    pub(crate) fn first(&self, items: &[Item]) -> Option<Item> {
        self.matches(items).first().map(|item| (*item).clone())
    }

    pub(crate) fn view<'a>(&'a self, items: &'a [Item]) -> Option<Element<'a, Message>> {
        if !self.open {
            return None;
        }
        let input = text_input(&crate::i18n::localize("搜索主机、笔记、命令和设置"), &self.query)
            .id(INPUT_ID)
            .on_input(Message::Query)
            .on_submit(Message::Submit)
            .padding([10, 12])
            .size(14)
            .font(config::typography().font());
        let mut results = column![].spacing(4);
        let matches = self.matches(items);
        if matches.is_empty() {
            results = results.push(style::caption("没有匹配项"));
        }
        for item in matches {
            let settings = matches!(item.kind, Kind::Settings(_));
            let title = if settings {
                crate::i18n::localize(&item.title)
            } else {
                item.title.clone()
            };
            let detail = if settings {
                crate::i18n::localize(&item.detail)
            } else {
                item.detail.clone()
            };
            let label = row![
                style::caption(item.section),
                style::raw_text(title),
            ]
            .spacing(8);
            let body = column![label, style::raw_caption(detail)].spacing(2);
            results = results.push(
                button(body)
                    .width(Fill)
                    .padding([8, 10])
                    .style(style::quiet)
                    .on_press(Message::Pick(item.clone())),
            );
        }
        let panel = container(
            column![
                style::heading("快速打开"),
                input,
                scrollable(results).height(Length::Fixed(360.0)),
            ]
            .spacing(10),
        )
        .width(Fill)
        .max_width(620)
        .padding(16)
        .style(|theme| style::card(theme, style::PANEL, 11));
        Some(
            opaque(
                container(panel)
                    .center(Fill)
                    .padding(48)
                    .style(|theme| style::surface(theme, style::SCRIM, 0)),
            )
            .into(),
        )
    }
}
