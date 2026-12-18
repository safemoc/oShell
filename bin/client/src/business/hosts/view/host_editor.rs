use iced::{
    Fill, Length, Padding, Theme, color,
    widget::{
        Space, button, checkbox, column, container, mouse_area, opaque, responsive, row, scrollable,
        stack, text, text_input,
    },
};

use super::{
    super::{Editor, EditorTab, Event, Field, HOST_EDITOR_SCROLL, Library, Message, TEST_INPUT_ID},
    View, divider,
    test_animation::TestIndicator,
};
use crate::{
    config,
    style::{
        ACCENT, BORDER, Icon, LARGE_PANEL, MUTED, PANEL, RED, SCRIM, TEXT, UiColor, caption, card,
        heading, icon, input, primary, quiet, secondary, section_heading, selected, surface,
        ui_input, ui_pick_list, ui_text,
    },
    system::{credentials::Secret, ssh::Auth},
};

const INSET: f32 = 24.0;
const MAX_WIDTH: f32 = 920.0;
const MAX_HEIGHT: u32 = 580;
const WINDOW_MARGIN: f32 = 16.0;
const EDITOR_FIELD: UiColor = UiColor::new(color!(0x303237), color!(0xf0f2f5));

impl Library {
    pub(super) fn host_dialog<'a>(&'a self, editor: &'a Editor) -> View<'a> {
        let draft = &editor.draft;
        let creating = draft.id.is_none();
        let title = if creating {
            "新建主机"
        } else {
            "编辑主机"
        };
        let enabled = editor.test.is_none() && !editor.saving;

        let dialog = responsive(move |size| {
            let width = (size.width - 2.0 * WINDOW_MARGIN).min(MAX_WIDTH);
            let tabs = row![
                tab("连接信息", EditorTab::Connection, editor.tab),
                tab("连接链路", EditorTab::Route, editor.tab),
                tab("高级选项", EditorTab::Advanced, editor.tab),
            ]
            .spacing(24)
            .padding(Padding::ZERO.left(INSET).right(INSET));
            let header = container(
                row![
                    column![
                        heading(title).size(config::typography().size + 3.0),
                        caption("连接配置保存在本地，密码和私钥口令由系统凭据库管理。"),
                    ]
                    .spacing(4)
                    .width(Fill),
                    button(icon(Icon::Close, MUTED, 15))
                        .padding(6)
                        .style(quiet)
                        .on_press_maybe((!editor.saving).then_some(Message(Event::CloseDialog))),
                ]
                .align_y(iced::Center),
            )
            .padding(Padding::ZERO.top(16).bottom(10).left(INSET).right(INSET));

            let body = match editor.tab {
                EditorTab::Connection => self.host_connection(editor, width < 740.0),
                EditorTab::Route => route(self, editor),
                EditorTab::Advanced => container(self.host_auth(editor))
                    .width(Fill)
                    .max_width(540)
                    .into(),
            };
            let scroll = scrollable(
                container(body).padding(Padding::ZERO.top(20).bottom(16).left(INSET).right(INSET)),
            )
            .id(HOST_EDITOR_SCROLL)
            .direction(scrollable::Direction::Vertical(
                scrollable::Scrollbar::new()
                    .width(4)
                    .scroller_width(3)
                    .margin(2),
            ))
            .height(Fill);

            let mut footer = column![divider()];
            let result = editor.current_test_result();
            let indicator = TestIndicator::new(editor, result, self.animation_frame);
            let connecting = indicator.connecting();
            let test_error = result
                .filter(|_| !connecting)
                .and_then(|result| result.error.as_deref());
            if let Some(error) = editor.error.as_deref().or(test_error) {
                footer = footer.push(
                    container(caption(error).style(RED.text_style()))
                        .padding(Padding::ZERO.top(8).left(INSET).right(INSET)),
                );
            }
            let typography = config::typography();
            let test_label = ui_text(indicator.label())
                .width((typography.size * 4.5).ceil())
                .height((typography.size * typography.line_height).ceil())
                .align_y(iced::Center)
                .wrapping(text::Wrapping::None);
            footer = footer.push(
                container(
                    row![
                        mouse_area(
                            button(
                                row![indicator.view(), test_label]
                                    .spacing(6)
                                    .align_y(iced::Center),
                            )
                            .style(secondary)
                            .padding([6, 12])
                            .on_press_maybe((enabled && !connecting).then_some(Message(Event::Test))),
                        )
                        .on_enter(Message(Event::TestButtonHover(true)))
                        .on_exit(Message(Event::TestButtonHover(false))),
                        Space::new().width(Fill),
                        button(ui_text("取消"))
                            .style(quiet)
                            .padding([6, 10])
                            .on_press_maybe(
                                (!editor.saving).then_some(Message(Event::CloseDialog))
                            ),
                        button(ui_text(if editor.saving {
                            "保存中…"
                        } else if creating {
                            "创建主机"
                        } else {
                            "保存修改"
                        }),)
                        .style(primary)
                        .padding([6, 14])
                        .on_press_maybe(enabled.then_some(Message(Event::SaveHost))),
                    ]
                    .spacing(8)
                    .align_y(iced::Center),
                )
                .padding([15.0, INSET]),
            );
            let panel = container(column![header, tabs, divider(), scroll, footer])
                .width(Fill)
                .height(Fill)
                .max_width(MAX_WIDTH)
                .max_height(MAX_HEIGHT)
                .clip(true)
                .style(|theme| card(theme, PANEL, 12));
            opaque(
                container(panel)
                    .padding(WINDOW_MARGIN)
                    .center(Fill)
                    .style(|theme| surface(theme, SCRIM, 0)),
            )
        });
        if let Some(test) = &editor.test
            && let Some(prompt) = &test.prompt
        {
            stack![
                dialog,
                prompt.view(
                    &test.endpoint.address,
                    TEST_INPUT_ID,
                    |input| Message(Event::EditTestPrompt(input)),
                    Message(Event::ConfirmTestPrompt),
                    Message(Event::CancelTestPrompt),
                )
            ]
            .into()
        } else {
            dialog.into()
        }
    }

    fn host_connection<'a>(&'a self, editor: &'a Editor, compact: bool) -> View<'a> {
        let draft = &editor.draft;
        let has_command = !draft.command.trim().is_empty();
        let mut command = stack![
            entry(
                Field::Command,
                "粘贴 SSH 命令，例如 ssh deploy@10.0.0.5 -p 2222",
                &draft.command
            )
            .id("host-command")
            .padding(
                Padding::ZERO
                    .top(10)
                    .bottom(10)
                    .left(34)
                    .right(if has_command { 72 } else { 10 })
            )
            .style(|theme, status| {
                let mut style = input(theme, status);
                style.background = LARGE_PANEL.resolve(theme).into();
                style.border.radius = 8.0.into();
                style
            })
            .on_submit(Message(Event::Import)),
            container(icon(Icon::Clipboard, MUTED, 14))
                .padding(Padding::ZERO.left(12))
                .center_y(Fill),
        ];
        if has_command {
            command = command.push(
                container(
                    button(ui_text("填充"))
                        .style(secondary)
                        .padding([3, 10])
                        .on_press(Message(Event::Import)),
                )
                .padding(Padding::ZERO.right(6))
                .align_right(Fill)
                .center_y(Fill),
            );
        }

        let basic = column![
            self.host_basic(editor),
            divider(),
            button(
                row![
                    icon(Icon::Split, MUTED, 15),
                    column![
                        heading("连接链路"),
                        caption(if draft.jump_ids.is_empty() {
                            "直连".to_owned()
                        } else {
                            format!("经 {} 台跳板", draft.jump_ids.len())
                        })
                    ]
                    .width(Fill),
                    icon(Icon::Chevron, MUTED, 14),
                ]
                .spacing(9)
                .align_y(iced::Center),
            )
            .style(quiet)
            .padding([4, 2])
            .width(Fill)
            .on_press(Message(Event::SelectEditorTab(EditorTab::Route))),
        ]
        .spacing(12);
        let connection = column![ssh_endpoint(editor), self.host_auth(editor)].spacing(20);
        let fields: View<'a> = if compact {
            column![basic, connection].spacing(20).into()
        } else {
            row![
                basic.width(Length::FillPortion(5)),
                connection.width(Length::FillPortion(7)),
            ]
            .spacing(24)
            .into()
        };
        column![command, fields].spacing(26).into()
    }

    fn host_basic<'a>(&'a self, editor: &'a Editor) -> View<'a> {
        let draft = &editor.draft;
        let groups = self.group_choices("不分组");
        let group = groups
            .iter()
            .find(|choice| choice.group.id == draft.group.id)
            .cloned();
        let groups = ui_pick_list(groups, group, |choice| {
            Message(Event::SelectGroup(choice.group))
        });

        let mut tag_entry = row![
            entry(Field::NewTag, "添加标签", &draft.new_tag).on_submit(Message(Event::AddTag)),
            button(icon(Icon::Plus, MUTED, 14))
                .style(secondary)
                .padding(6)
                .on_press(Message(Event::AddTag)),
        ]
        .spacing(4)
        .align_y(iced::Center);
        if !self.inventory.tags.is_empty() {
            tag_entry = tag_entry.push(
                button(icon(
                    if editor.tags_expanded {
                        Icon::ChevronDown
                    } else {
                        Icon::Chevron
                    },
                    MUTED,
                    14,
                ))
                .style(secondary)
                .padding(6)
                .on_press(Message(Event::ToggleEditorTags)),
            );
        }
        let mut tags = column![tag_entry].spacing(4);
        if !draft.tags.is_empty() || editor.tags_expanded {
            let available = self.inventory.tags.iter().filter(|tag| {
                editor.tags_expanded
                    && !draft
                        .tags
                        .iter()
                        .any(|chosen| chosen.eq_ignore_ascii_case(tag))
            });
            let chips = draft.tags.iter().chain(available).map(|tag| {
                let active = draft
                    .tags
                    .iter()
                    .any(|chosen| chosen.eq_ignore_ascii_case(tag));
                button(
                    ui_text(format!("{} {tag}", if active { "✓" } else { "#" }))
                        .wrapping(text::Wrapping::WordOrGlyph),
                )
                .padding([3, 7])
                .style(if active { selected } else { secondary })
                .on_press(Message(Event::ToggleTag(tag.clone())))
                .into()
            });
            tags = tags.push(row(chips).spacing(4).wrap());
        }
        section(
            "基本信息",
            [
                field(
                    "显示名称",
                    entry(Field::Name, "留空则使用地址", &draft.name).id("host-name"),
                ),
                field("分组", groups),
                field("标签", tags),
                field(
                    "备注",
                    entry(Field::Notes, "用途、负责人或变更窗口", &draft.notes),
                ),
            ],
        )
    }

    fn host_auth<'a>(&'a self, editor: &'a Editor) -> View<'a> {
        let draft = &editor.draft;
        let mut choices = vec![CredentialChoice {
            id: None,
            label: "手动填写".to_owned(),
        }];
        choices.extend(self.inventory.credentials.iter().map(|credential| {
            let kind = if credential.key_path.is_some() {
                "SSH 私钥"
            } else {
                "密码"
            };
            let label = if credential.username.is_empty() {
                format!("{} · {kind}", credential.name)
            } else {
                format!("{} · {} · {kind}", credential.name, credential.username)
            };
            CredentialChoice {
                id: Some(credential.id),
                label,
            }
        }));
        let current = choices
            .iter()
            .find(|choice| choice.id == draft.library_credential_id)
            .cloned();
        let picker = ui_pick_list(choices, current, |choice| {
            Message(Event::SelectHostCredential(choice.id))
        });
        let mut fields = vec![field("凭证来源", picker)];
        if draft.library_credential_id.is_some() {
            fields.push(field("方式", ui_text(draft.auth.to_string())));
            if draft.auth == Auth::IdentityFile {
                fields.push(field(
                    "私钥",
                    caption(if super::super::identity::managed(&draft.key_path) { "由 oShell 管理" } else { "旧版文件引用" }),
                ));
            }
            return column![
                section("认证", fields),
                container(caption(
                    "连接时读取已选凭证；不会在表单中显示密码或私钥口令。"
                ))
                .padding([2, 12])
            ]
            .spacing(7)
            .width(Fill)
            .into();
        }

        let method = ui_pick_list(Auth::EDITOR_CHOICES, Some(draft.auth), |auth| {
            Message(Event::SelectAuth(auth))
        });
        fields.push(field("方式", method));
        let mut clear_password = None;
        let description = match draft.auth {
            Auth::Password | Auth::IdentityFile => {
                let key = draft.auth == Auth::IdentityFile;
                if key {
                    fields.push(field(
                        "私钥",
                        super::private_key_input(
                            if draft.private_key.is_some() { "已选私钥" }
                            else if super::super::identity::managed(&draft.key_path) { "由 oShell 管理" }
                            else if !draft.key_path.is_empty() { "旧版文件引用" }
                            else { "尚未选择私钥" },
                            true
                        ),
                    ));
                }
                let saved = draft.id.and_then(|id| self.host(id)).is_some_and(|host| {
                    host.library_credential_id.is_none()
                        && host.credential_id.is_some()
                        && draft
                            .endpoint()
                            .is_ok_and(|endpoint| endpoint == host.endpoint)
                });
                let placeholder = if saved && !draft.clear_password {
                    if key {
                        "留空保留已保存口令"
                    } else {
                        "留空保留已保存密码"
                    }
                } else if key {
                    "可选，未加密的私钥可留空"
                } else {
                    ""
                };
                fields.push(field(
                    if key { "私钥口令" } else { "密码" },
                    ui_input(placeholder, draft.password.expose())
                        .id("host-password")
                        .secure(true)
                        .padding([6, 9])
                        .style(editor_input)
                        .on_input(|value| Message(Event::EditPassword(Secret::new(value)))),
                ));
                if saved {
                    clear_password = Some(
                        button(ui_text(if draft.clear_password {
                            "撤销移除"
                        } else if key {
                            "移除已保存口令"
                        } else {
                            "移除已保存密码"
                        }))
                        .style(quiet)
                        .padding([3, 6])
                        .on_press(Message(Event::ClearPassword)),
                    );
                }
                fields.push(field(
                    "复用",
                    checkbox(draft.credential_name.is_some())
                        .label("保存到凭证库")
                        .on_toggle(|save| Message(Event::SaveToCredentialLibrary(save))),
                ));
                if let Some(name) = draft.credential_name.as_deref() {
                    fields.push(field(
                        "凭证名称",
                        ui_input("如：公司服务器", name)
                            .id("host-credential-name")
                            .padding([6, 9])
                            .style(editor_input)
                            .on_input(|name| Message(Event::EditReusableCredentialName(name))),
                    ));
                }
                if key {
                    "只保存本地私钥路径与可选口令，不复制私钥文件。"
                } else if saved && !draft.clear_password {
                    "已保存的密码由系统凭据库管理。"
                } else {
                    "留空可在连接时输入密码。"
                }
            }
            Auth::Agent => "这是已保存的认证方式。切换后，不再提供此选项。",
            Auth::Default => "使用系统 OpenSSH 的默认认证配置。",
        };
        let mut hint = row![caption(description).width(Fill)]
            .spacing(8)
            .align_y(iced::Center);
        if let Some(button) = clear_password {
            hint = hint.push(button);
        }
        column![section("认证", fields), container(hint).padding([2, 12])]
            .spacing(7)
            .width(Fill)
            .into()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct CredentialChoice {
    id: Option<i64>,
    label: String,
}

impl std::fmt::Display for CredentialChoice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.label)
    }
}

fn ssh_endpoint(editor: &Editor) -> View<'_> {
    let draft = &editor.draft;
    let protocol = container(
        row![
            container(heading("SSH"))
                .style(|theme| surface(theme, BORDER, 4))
                .padding([3, 9]),
        ]
        .spacing(10)
        .align_y(iced::Center)
        .padding(Padding::ZERO.top(2).bottom(2).left(2).right(10)),
    )
    .style(|theme| surface(theme, EDITOR_FIELD, 5));
    section(
        "连接",
        [
            field("协议", protocol),
            field(
                "地址",
                row![
                    entry(Field::Address, "地址或域名", &draft.address).id("host-address"),
                    caption("端口"),
                    entry(Field::Port, "22", &draft.port)
                        .id("host-port")
                        .width(72),
                ]
                .spacing(9)
                .align_y(iced::Center),
            ),
            field(
                "用户",
                entry(Field::User, "留空使用系统默认用户", &draft.user),
            ),
        ],
    )
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct HopChoice {
    id: i64,
    label: String,
}

impl std::fmt::Display for HopChoice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.label)
    }
}

fn route<'a>(library: &'a Library, editor: &'a Editor) -> View<'a> {
    let draft = &editor.draft;
    let active = editor.test.is_none() && !editor.saving;
    let mut nodes = column![
        heading("连接链路"),
        caption("本机 → 按顺序连接下列跳板 → 目标主机")
    ]
    .spacing(8);
    if draft.jump_ids.is_empty() {
        nodes = nodes.push(caption("当前为直连；选择已保存的主机作为跳板。"));
    }
    for (index, id) in draft.jump_ids.iter().enumerate() {
        let label = library
            .host(*id)
            .map(|h| {
                format!(
                    "{}. {} · {}:{}",
                    index + 1,
                    h.name,
                    h.endpoint.address,
                    h.endpoint.port
                )
            })
            .unwrap_or_else(|| format!("{}. 不可用的跳板", index + 1));
        nodes = nodes.push(
            row![
                ui_text(label)
                    .width(Fill)
                    .wrapping(text::Wrapping::WordOrGlyph),
                button(ui_text("↑")).style(quiet).on_press_maybe(
                    (active && index > 0).then_some(Message(Event::MoveHop(index, false)))
                ),
                button(ui_text("↓")).style(quiet).on_press_maybe(
                    (active && index + 1 < draft.jump_ids.len())
                        .then_some(Message(Event::MoveHop(index, true)))
                ),
                button(ui_text("移除"))
                    .style(quiet)
                    .on_press_maybe(active.then_some(Message(Event::RemoveHop(index)))),
            ]
            .spacing(5)
            .align_y(iced::Center),
        );
    }
    let choices: Vec<_> = library
        .inventory
        .hosts
        .iter()
        .filter(|h| {
            Some(h.id) != draft.id
                && !draft.jump_ids.contains(&h.id)
                && h.jump_ids.is_empty()
                && crate::system::ssh::validate_hop(&h.endpoint)
        })
        .map(|h| HopChoice {
            id: h.id,
            label: format!("{} · {}:{}", h.name, h.endpoint.address, h.endpoint.port),
        })
        .collect();
    if active && draft.jump_ids.len() < 6 && !choices.is_empty() {
        nodes = nodes.push(
            ui_pick_list(choices, None, |h: HopChoice| Message(Event::AddHop(h.id)))
                .placeholder("添加跳板主机"),
        );
    } else if draft.jump_ids.len() < 6 && choices.is_empty() {
        nodes = nodes.push(caption(
            "没有其他可选跳板。先在主机库添加使用密钥认证的直连主机。",
        ));
    }
    nodes = nodes.push(caption(
        "跳板须预先验证主机指纹（可先直连核对），只用已配置的密钥；失败不会改为直连。",
    ));
    container(nodes).width(Fill).max_width(620).into()
}

fn tab(label: &'static str, tab: EditorTab, current: EditorTab) -> View<'static> {
    let active = tab == current;
    column![
        button(ui_text(label).style(if active { TEXT } else { MUTED }.text_style()))
            .style(quiet)
            .padding([9, 0])
            .on_press(Message(Event::SelectEditorTab(tab))),
        container(Space::new().height(2))
            .width(Fill)
            .style(move |theme| {
                if active {
                    surface(theme, ACCENT, 0)
                } else {
                    container::Style::default()
                }
            }),
    ]
    .width(Length::Shrink)
    .into()
}

fn section<'a>(title: &'static str, fields: impl IntoIterator<Item = View<'a>>) -> View<'a> {
    let mut rows = column![];
    for (index, field) in fields.into_iter().enumerate() {
        if index > 0 {
            rows = rows.push(divider());
        }
        rows = rows.push(field);
    }
    column![
        section_heading(title),
        container(rows)
            .width(Fill)
            .style(|theme| surface(theme, LARGE_PANEL, 10)),
    ]
    .spacing(4)
    .width(Fill)
    .into()
}

fn field<'a>(title: &'static str, content: impl Into<View<'a>>) -> View<'a> {
    row![caption(title).width(63), content.into()]
        .spacing(4)
        .padding([6, 9])
        .align_y(iced::Center)
        .width(Fill)
        .into()
}

fn entry<'a>(field: Field, placeholder: &str, value: &str) -> text_input::TextInput<'a, Message> {
    ui_input(placeholder, value)
        .padding([6, 9])
        .style(editor_input)
        .on_input(move |value| Message(Event::EditField(field, value)))
}

fn editor_input(theme: &Theme, status: text_input::Status) -> text_input::Style {
    let mut style = input(theme, status);
    style.background = EDITOR_FIELD.resolve(theme).into();
    if !matches!(status, text_input::Status::Focused { .. }) {
        style.border.width = 0.0;
    }
    style
}
