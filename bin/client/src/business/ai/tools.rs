//! User-controlled local operations panel for the SRE assistant.
//! These actions are deliberately not callable by the model.
use super::view::command_button;
use super::{Message, TerminalContext};
use crate::style::{self, caption, heading, raw_caption, raw_text, ui_input};
use iced::{
    Center, Element, Fill,
    widget::{checkbox, column, row, scrollable, text_editor},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Kind {
    #[default]
    Ssh,
    Notes,
    Commands,
    Monitor,
    Sql,
}

#[derive(Debug, Clone)]
pub(crate) enum Action {
    Select(Kind),
    Title(String),
    Body(text_editor::Action),
    Tags(String),
    Scope(bool),
    SaveNote,
    SaveCommand,
    AttachMonitor,
    EditSql(text_editor::Action),
    UseSql(String),
    ReviewSql,
    CancelSqlReview,
    ConfirmSql,
    AttachSqlResult,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SqlTarget {
    pub id: String,
    pub name: String,
    pub read_only: bool,
}

#[derive(Clone)]
pub(crate) struct SqlReview {
    pub target: SqlTarget,
    pub query: String,
}

#[derive(Default)]
pub(crate) struct LocalTools {
    pub kind: Kind,
    pub title: String,
    pub body: text_editor::Content,
    pub tags: String,
    pub scope: bool,
    pub sql: text_editor::Content,
    pub sql_review: Option<SqlReview>,
    pub sql_last: Option<SqlReview>,
    pub sql_running: bool,
    pub sql_result: Option<Result<String, String>>,
    pub notice: Option<String>,
}

impl LocalTools {
    pub(crate) fn edit(&mut self, action: Action) {
        match action {
            Action::Select(kind) => {
                if self.kind != kind {
                    self.kind = kind;
                    self.notice = None;
                }
            }
            Action::Title(value) => self.title = value,
            Action::Body(action) => self.body.perform(action),
            Action::Tags(value) => self.tags = value,
            Action::Scope(scope) => self.scope = scope,
            Action::EditSql(action) => {
                self.sql.perform(action);
                self.sql_review = None;
            }
            Action::UseSql(query) => {
                self.kind = Kind::Sql;
                self.sql = text_editor::Content::with_text(&query);
                self.sql_review = None;
            }
            Action::CancelSqlReview => self.sql_review = None,
            _ => {}
        }
    }

    pub(crate) fn review_sql(&mut self, target: Option<SqlTarget>, agent: bool) {
        self.sql_review = None;
        let Some(target) = target else {
            self.notice = Some("请先在 SQL 工作台连接目标数据库。".into());
            return;
        };
        let query = self.sql.text().trim().to_owned();
        if query.is_empty() || query.len() > 64 * 1024 {
            self.notice = Some("请输入 SQL，最多 64 KB。".into());
            return;
        }
        if !agent && (!target.read_only || !readonly_query(&query)) {
            self.notice = Some("问答模式仅允许已有只读连接上的单条 SELECT 查询。".into());
            return;
        }
        self.notice = None;
        self.sql_review = Some(SqlReview { target, query });
    }

    pub(crate) fn approved_sql(
        &mut self,
        active: Option<SqlTarget>,
        agent: bool,
    ) -> Option<SqlReview> {
        let review = self.sql_review.take()?;
        if self.sql_running
            || active.as_ref() != Some(&review.target)
            || self.sql.text().trim() != review.query
            || (!agent && (!review.target.read_only || !readonly_query(&review.query)))
        {
            self.notice = Some("数据库、权限或语句已变化，未执行；请重新审核。".into());
            return None;
        }
        Some(review)
    }

    pub(crate) fn saved(&mut self, result: Result<usize, String>, what: &str) {
        match result {
            Ok(_) => {
                self.notice = Some(format!("{what}已保存。"));
                self.title.clear();
                self.body = text_editor::Content::new();
                self.tags.clear();
            }
            Err(error) => self.notice = Some(error),
        }
    }
}

// Conservative secondary check; the actual database connection must ALSO be read-only.
// The database engine supplies read-only transactions or SQLite read-only handles.
pub(super) fn readonly_query(query: &str) -> bool {
    let query = query.trim().trim_end_matches(';').trim_end();
    let mut words = query
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_uppercase);
    if words.next().as_deref() != Some("SELECT")
        || query.contains(';')
        || query.contains("--")
        || query.contains("/*")
    {
        return false;
    }
    !words.any(|word| {
        matches!(
            word.as_str(),
            "INSERT"
                | "UPDATE"
                | "DELETE"
                | "DROP"
                | "ALTER"
                | "CREATE"
                | "TRUNCATE"
                | "COPY"
                | "CALL"
                | "EXECUTE"
                | "INTO"
                | "ATTACH"
                | "DETACH"
                | "SET"
                | "LOCK"
                | "GRANT"
                | "REVOKE"
        )
    })
}

fn action_button(label: &'static str, action: Action, enabled: bool) -> Element<'static, Message> {
    command_button(label, Message::Local(action), enabled, false)
}

pub(super) fn toolbar(tools: &LocalTools, agent: bool) -> Element<'static, Message> {
    let buttons = [
        ("SSH", Kind::Ssh),
        ("笔记", Kind::Notes),
        ("命令库", Kind::Commands),
        ("系统监控", Kind::Monitor),
        ("SQL", Kind::Sql),
    ];
    row(buttons
        .into_iter()
        .filter(|(_, kind)| agent || !matches!(kind, Kind::Notes | Kind::Commands))
        .map(|(label, kind)| {
            command_button(
                label,
                Message::Local(Action::Select(kind)),
                true,
                tools.kind == kind,
            )
        }))
    .spacing(4)
    .align_y(Center)
    .wrap()
    .into()
}

pub(super) fn view<'a>(
    tools: &'a LocalTools,
    terminal: Option<&TerminalContext>,
    sql_target: Option<&SqlTarget>,
    agent: bool,
) -> Element<'a, Message> {
    let mut content = column![].spacing(5).width(Fill);
    match tools.kind {
        Kind::Ssh => {}
        Kind::Notes | Kind::Commands => {
            let note = tools.kind == Kind::Notes;
            content = content.push(
                ui_input(if note { "笔记标题" } else { "命令名称" }, &tools.title)
                    .padding([5, 8])
                    .on_input(|value| Message::Local(Action::Title(value))),
            );
            content = content.push(
                style::ui_editor(&tools.body)
                    .height(72)
                    .placeholder(crate::i18n::localize(if note {
                        "笔记内容（本地保存）"
                    } else {
                        "要保存的命令（不执行）"
                    }))
                    .on_action(|action| Message::Local(Action::Body(action))),
            );
            content = content.push(
                ui_input(
                    if note {
                        "标签（可选）"
                    } else {
                        "命令说明（可选）"
                    },
                    &tools.tags,
                )
                .padding([5, 8])
                .on_input(|value| Message::Local(Action::Tags(value))),
            );
            if note {
                content = content.push(
                    checkbox(tools.scope)
                        .label(crate::i18n::localize("关联当前主机"))
                        .on_toggle(|value| Message::Local(Action::Scope(value))),
                );
            }
            content = content.push(action_button(
                if note {
                    "确认保存笔记"
                } else {
                    "确认保存命令"
                },
                if note {
                    Action::SaveNote
                } else {
                    Action::SaveCommand
                },
                !tools.title.trim().is_empty() && !tools.body.text().trim().is_empty(),
            ));
        }
        Kind::Monitor => {
            content = content.push(caption(
                "仅读取当前终端已有且匹配的监控快照，不会自动采集或发送。",
            ));
            content = content.push(action_button(
                "将当前监控带入草稿",
                Action::AttachMonitor,
                terminal.is_some(),
            ));
        }
        Kind::Sql => {
            content = content.push(match sql_target {
                Some(target) => raw_caption(format!(
                    "数据库：{} · {}",
                    target.name,
                    if target.read_only {
                        "只读"
                    } else {
                        "有写入权限"
                    }
                )),
                None => caption("请先在 SQL 工作台连接目标数据库。"),
            });
            if tools.sql_running {
                content = content.push(caption("当前 SQL 执行中，请等待数据库工作台返回结果。"));
            } else if let Some(review) = &tools.sql_review {
                content = content.push(heading(format!("审核 SQL：{}", review.target.name)));
                content = content.push(caption(if agent {
                    "将按当前数据库权限执行完整语句，写操作可能改变数据。"
                } else {
                    "问答模式将通过已连接的只读数据库执行 SELECT 查询。"
                }));
                content = content.push(scrollable(raw_text(&review.query)).height(80));
                content = content.push(
                    row![
                        action_button("取消", Action::CancelSqlReview, true),
                        action_button(
                            "确认执行 SQL",
                            Action::ConfirmSql,
                            sql_target == Some(&review.target)
                        ),
                    ]
                    .spacing(6)
                    .wrap(),
                );
            } else {
                content = content.push(
                    style::ui_editor(&tools.sql)
                        .height(72)
                        .placeholder(crate::i18n::localize("输入 SQL 后审核执行"))
                        .on_action(|action| Message::Local(Action::EditSql(action))),
                );
                content = content.push(action_button(
                    "审核 SQL",
                    Action::ReviewSql,
                    sql_target.is_some() && !tools.sql.text().trim().is_empty(),
                ));
            }
            if let Some(last) = &tools.sql_last {
                content = content.push(raw_caption(format!("最近提交：{}", last.target.name)));
                if let Some(result) = &tools.sql_result {
                    content = content.push(caption(if result.is_ok() {
                        "SQL 已成功返回"
                    } else {
                        "SQL 未确认成功"
                    }));
                    if crate::config::ai_visibility()
                        == crate::config::ExecutionVisibility::Explicit
                    {
                        content = content.push(raw_caption(&last.query));
                        content = content.push(
                            scrollable(raw_text(match result {
                                Ok(text) | Err(text) => text,
                            }))
                            .height(84),
                        );
                    }
                }
                content = content.push(action_button(
                    "将 SQL 执行结果带入草稿",
                    Action::AttachSqlResult,
                    tools.sql_result.is_some()
                        || (!tools.sql_running && sql_target == Some(&last.target)),
                ));
            }
        }
    }
    if let Some(note) = &tools.notice {
        content = content.push(raw_caption(note));
    }
    content.into()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn qa_sql_requires_read_only_connection_and_single_select() {
        let target = SqlTarget {
            id: "db-a".into(),
            name: "fixture".into(),
            read_only: true,
        };
        let mut tools = LocalTools::default();
        tools.sql = text_editor::Content::with_text("SELECT 1");
        tools.review_sql(
            Some(SqlTarget {
                read_only: false,
                ..target.clone()
            }),
            false,
        );
        assert!(tools.sql_review.is_none());
        tools.review_sql(Some(target.clone()), false);
        assert!(tools.sql_review.is_some());
        assert!(tools.approved_sql(Some(target.clone()), false).is_some());
        for sql in [
            "DELETE FROM x",
            "SELECT 1; DELETE FROM x",
            "SELECT 1 INTO OUTFILE '/tmp/x'",
            "/*x*/ SELECT 1",
        ] {
            tools.sql = text_editor::Content::with_text(sql);
            tools.review_sql(Some(target.clone()), false);
            assert!(tools.sql_review.is_none(), "{sql}");
        }
    }

    #[test]
    fn sql_review_is_bound_to_target_permissions_and_exact_statement() {
        let mut tools = LocalTools::default();
        let target = SqlTarget {
            id: "db-a".into(),
            name: "fixture".into(),
            read_only: true,
        };
        tools.sql = text_editor::Content::with_text("SELECT 1");
        tools.review_sql(Some(target.clone()), true);
        assert!(
            tools
                .approved_sql(
                    Some(SqlTarget {
                        read_only: false,
                        ..target.clone()
                    }),
                    true
                )
                .is_none()
        );
        tools.review_sql(Some(target.clone()), true);
        tools.sql = text_editor::Content::with_text("DELETE FROM fixture");
        assert!(tools.approved_sql(Some(target.clone()), true).is_none());
        tools.sql = text_editor::Content::with_text("SELECT 1");
        tools.review_sql(Some(target.clone()), true);
        assert_eq!(
            tools.approved_sql(Some(target), true).unwrap().query,
            "SELECT 1"
        );
        assert!(tools.approved_sql(None, true).is_none());
    }
}
