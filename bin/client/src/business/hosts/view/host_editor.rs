use iced::{
    Fill, Length, Padding, Theme, color,
    widget::{
        Space, button, checkbox, column, container, mouse_area, opaque, responsive, row,
        scrollable, stack, text, text_input,
    },
};

use super::{
    super::{
        Editor, EditorTab, Event, Field, HOST_EDITOR_SCROLL, Library, Message, TEST_INPUT_ID,
        route::{HopDraft, Jump, Mode, RouteField},
    },
    View, divider,
    test_animation::TestIndicator,
};
use crate::{
    config,
    style::{
        ACCENT, FIELD, Icon, LARGE_PANEL, MUTED, PANEL, RED, SCRIM, SUCCESS, TEXT, UiColor,
        caption, card, heading, icon, input, primary, quiet, raw_text, secondary, section_heading,
        selected, surface, ui_editor, ui_input, ui_pick_list, ui_text,
    },
    system::{
        credentials::Secret,
        ssh::{Auth, MAX_HOPS, ProxyKind},
    },
};

const MAX_WIDTH: f32 = 1000.0;
const MAX_HEIGHT: u32 = 580;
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
        let current_tab = editor.tab;
        let enabled = editor.test.is_none() && !editor.saving;

        let dialog = responsive(move |size| {
            // Interpolate from the minimum workspace height to the full-size form.
            let layout = EditorLayout {
                height_progress: ((size.height - 400.0) / 170.0).clamp(0.0, 1.0),
                narrow: size.width < 800.0,
            };
            let margin = if layout.narrow {
                8.0
            } else {
                layout.vertical(8, 16)
            };
            let inset = if layout.narrow { 16.0 } else { 24.0 };
            let mut tabs = row![tab("连接信息", EditorTab::Connection, current_tab)]
                .spacing(if layout.narrow { 16 } else { 24 })
                .align_y(iced::Center);
            tabs = tabs.push(tab("连接链路", EditorTab::Route, current_tab));
            tabs = tabs.push(tab("高级选项", EditorTab::Advanced, current_tab));
            let tabs = tabs.padding(
                Padding::ZERO
                    .bottom(layout.vertical(0, 8))
                    .left(inset)
                    .right(inset),
            );
            let header = container(
                row![
                    heading(title).size(config::typography().size + 3.0),
                    caption("连接配置保存在本地，密码和私钥口令由系统凭据库管理。").width(Fill),
                    button(icon(Icon::Close, MUTED, 15))
                        .padding(6)
                        .style(quiet)
                        .on_press_maybe((!editor.saving).then_some(Message(Event::CloseDialog))),
                ]
                .align_y(iced::Center)
                .spacing(12),
            )
            .padding(
                Padding::ZERO
                    .top(layout.vertical(10, 16))
                    .bottom(layout.vertical(4, 12))
                    .left(inset)
                    .right(inset),
            );

            let body = match current_tab {
                EditorTab::Connection => self.host_connection(editor, layout),
                EditorTab::Route => route(self, editor, layout),
                EditorTab::Advanced => advanced(editor, layout),
            };
            let scroll = scrollable(
                container(body).padding(
                    Padding::ZERO
                        .top(layout.vertical(8, 16))
                        .bottom(layout.vertical(4, 16))
                        .left(inset)
                        .right(inset),
                ),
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
                        .padding(Padding::ZERO.top(8).left(inset).right(inset)),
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
                            .padding([layout.vertical(6, 8), 12.0])
                            .on_press_maybe(
                                (enabled && !connecting).then_some(Message(Event::Test))
                            ),
                        )
                        .on_enter(Message(Event::TestButtonHover(true)))
                        .on_exit(Message(Event::TestButtonHover(false))),
                        Space::new().width(Fill),
                        button(ui_text("取消"))
                            .style(quiet)
                            .padding([layout.vertical(6, 8), 10.0])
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
                        .padding([layout.vertical(6, 8), 14.0])
                        .on_press_maybe(enabled.then_some(Message(Event::SaveHost))),
                    ]
                    .spacing(8)
                    .align_y(iced::Center),
                )
                .padding([layout.vertical(8, 14), inset]),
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
                    .padding(margin)
                    .center(Fill)
                    .style(|theme| surface(theme, SCRIM, 0)),
            )
        });
        if let Some(test) = &editor.test
            && let Some(prompt) = &test.prompt
        {
            let address = test
                .prompt_hop
                .and_then(|index| draft.route.jumps.get(index))
                .and_then(|jump| match jump {
                    Jump::Saved(id) => self.host(*id).map(|host| host.endpoint.address.as_str()),
                    Jump::Inline(hop) => Some(hop.address.as_str()),
                })
                .unwrap_or(&test.endpoint.address);
            stack![
                dialog,
                prompt.view(
                    address,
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

    fn host_connection<'a>(&'a self, editor: &'a Editor, layout: EditorLayout) -> View<'a> {
        let authentication = self.host_auth(editor, layout);
        let connection = column![
            ssh_endpoint(editor, layout),
            self.host_basic(editor, layout)
        ]
        .spacing(layout.vertical(6, 14));
        row![
            connection.width(Length::FillPortion(5)),
            container(authentication).width(Length::FillPortion(6)),
        ]
        .spacing(if layout.narrow { 14 } else { 24 })
        .into()
    }

    fn host_basic<'a>(&'a self, editor: &'a Editor, layout: EditorLayout) -> View<'a> {
        let draft = &editor.draft;
        let groups = self.group_choices("不分组");
        let group = groups
            .iter()
            .find(|choice| choice.group.id == draft.group.id)
            .cloned();
        let groups = ui_pick_list(groups, group, |choice| {
            Message(Event::SelectGroup(choice.group))
        })
        .padding(layout.input_padding());

        let mut tag_entry = row![
            layout
                .entry(Field::NewTag, "添加标签", &draft.new_tag)
                .on_submit(Message(Event::AddTag)),
            button(icon(Icon::Plus, MUTED, 14))
                .style(secondary)
                .padding(layout.vertical(6, 8))
                .on_press(Message(Event::AddTag)),
        ]
        .spacing(if layout.narrow { 4 } else { 8 })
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
                .padding(layout.vertical(6, 8))
                .on_press(Message(Event::ToggleEditorTags)),
            );
        }
        let mut tags = column![tag_entry].spacing(layout.vertical(4, 8));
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
                    raw_text(format!("{} {tag}", if active { "✓" } else { "#" }))
                        .wrapping(text::Wrapping::None),
                )
                .padding([2, 7])
                .style(if active { selected } else { secondary })
                .on_press(Message(Event::ToggleTag(tag.clone())))
                .into()
            });
            tags = tags.push(
                scrollable(row(chips).spacing(4))
                    .direction(scrollable::Direction::Horizontal(
                        scrollable::Scrollbar::new().width(4).scroller_width(3),
                    ))
                    .width(Fill),
            );
        }
        layout.section(
            "基本信息",
            [
                layout.field(
                    "显示名称",
                    layout
                        .entry(Field::Name, "留空则使用地址", &draft.name)
                        .id("host-name"),
                ),
                layout.field("分组", groups),
                layout.field("标签", tags),
                layout.field(
                    "备注",
                    layout.entry(Field::Notes, "用途、负责人或变更窗口", &draft.notes),
                ),
            ],
        )
    }

    fn host_auth<'a>(&'a self, editor: &'a Editor, layout: EditorLayout) -> View<'a> {
        let draft = &editor.draft;
        let mut choices = vec![CredentialChoice {
            id: None,
            label: crate::i18n::localize("手动填写"),
        }];
        choices.extend(self.inventory.credentials.iter().map(|credential| {
            let kind = crate::i18n::localize(if credential.key_path.is_some() {
                "SSH 私钥"
            } else {
                "密码"
            });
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
        })
        .padding(layout.input_padding());
        let mut fields = vec![layout.field("凭证来源", picker)];
        if draft.library_credential_id.is_some() {
            fields.push(layout.field("方式", ui_text(draft.auth.to_string())));
            if draft.auth == Auth::IdentityFile {
                fields.push(layout.field(
                    "私钥",
                    caption(if super::super::identity::managed(&draft.key_path) {
                        "由 oShell 管理"
                    } else {
                        "旧版文件引用"
                    }),
                ));
            }
            return column![
                layout.section("认证", fields),
                container(caption(
                    "连接时读取已选凭证；不会在表单中显示密码或私钥口令。"
                ))
                .padding([2, 12])
            ]
            .spacing(layout.vertical(7, 10))
            .width(Fill)
            .into();
        }

        let method = ui_pick_list(Auth::EDITOR_CHOICES, Some(draft.auth), |auth| {
            Message(Event::SelectAuth(auth))
        })
        .padding(layout.input_padding());
        fields.push(layout.field("方式", method));
        let mut clear_password = None;
        let description = match draft.auth {
            Auth::Password | Auth::IdentityFile => {
                let key = draft.auth == Auth::IdentityFile;
                if key {
                    fields.push(layout.field(
                        "私钥",
                        super::private_key_input(
                            if draft.private_key.is_some() {
                                "已选私钥"
                            } else if super::super::identity::managed(&draft.key_path) {
                                "由 oShell 管理"
                            } else if !draft.key_path.is_empty() {
                                "旧版文件引用"
                            } else {
                                "尚未选择私钥"
                            },
                            true,
                        ),
                    ));
                }
                let saved = draft.id.and_then(|id| self.host(id)).is_some_and(|host| {
                    host.library_credential_id.is_none()
                        && host.credential_id.is_some()
                        && draft
                            .endpoint()
                            .is_ok_and(|endpoint| endpoint == host.endpoint)
                }) || (draft.id.is_none()
                    && draft.library_credential_id.is_none()
                    && draft.copy_credential_id.is_some());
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
                fields.push(
                    layout.field(
                        if key { "私钥口令" } else { "密码" },
                        ui_input(placeholder, draft.password.expose())
                            .id("host-password")
                            .secure(true)
                            .padding(layout.input_padding())
                            .style(editor_input)
                            .on_input(|value| Message(Event::EditPassword(Secret::new(value)))),
                    ),
                );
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
                let mut reuse = row![
                    checkbox(draft.credential_name.is_some())
                        .label(crate::i18n::localize("保存到凭证库"))
                        .on_toggle(|save| Message(Event::SaveToCredentialLibrary(save)))
                ]
                .spacing(8)
                .align_y(iced::Center);
                if let Some(name) = draft.credential_name.as_deref() {
                    reuse = reuse.push(
                        ui_input("凭证名称", name)
                            .id("host-credential-name")
                            .padding(layout.input_padding())
                            .style(editor_input)
                            .on_input(|name| Message(Event::EditReusableCredentialName(name))),
                    );
                }
                let typography = config::typography();
                let input_height = (typography.size * typography.line_height).ceil()
                    + 2.0 * layout.input_padding()[0];
                fields.push(layout.field(
                    "复用",
                    row![Space::new().height(input_height), reuse].align_y(iced::Center),
                ));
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
        column![
            layout.section("认证", fields),
            container(hint).padding([2, 12])
        ]
        .spacing(layout.vertical(7, 10))
        .width(Fill)
        .into()
    }
}

fn command_import(editor: &Editor, layout: EditorLayout) -> View<'_> {
    let command = &editor.draft.command;
    let has_command = !command.trim().is_empty();
    let mut field = stack![
        layout
            .entry(
                Field::Command,
                "粘贴 SSH 命令，如 ssh deploy@10.0.0.5",
                command
            )
            .id("host-command")
            .padding(
                Padding::ZERO
                    .top(layout.vertical(6, 9))
                    .bottom(layout.vertical(6, 9))
                    .left(34)
                    .right(if has_command { 72 } else { 10 })
            )
            .style(editor_input)
            .on_submit(Message(Event::Import)),
        container(icon(Icon::Clipboard, MUTED, 14))
            .padding(Padding::ZERO.left(12))
            .center_y(Fill),
    ];
    if has_command {
        field = field.push(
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
    field.width(Fill).into()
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

fn ssh_endpoint(editor: &Editor, layout: EditorLayout) -> View<'_> {
    let draft = &editor.draft;
    layout.section(
        "SSH 连接",
        [
            layout.field("命令", command_import(editor, layout)),
            layout.field(
                "地址",
                row![
                    layout
                        .entry(Field::Address, "地址或域名", &draft.address)
                        .id("host-address"),
                    caption("端口"),
                    layout
                        .entry(Field::Port, "22", &draft.port)
                        .id("host-port")
                        .width(if layout.narrow { 64 } else { 76 }),
                ]
                .spacing(9)
                .align_y(iced::Center),
            ),
            layout.field(
                "用户",
                layout.entry(Field::User, "留空使用系统默认用户", &draft.user),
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

const ENCODINGS: [&str; 3] = ["UTF-8", "GBK", "GB18030"];
const BACKSPACES: [&str; 2] = ["DEL", "BS"];
const TERM_TYPES: [&str; 4] = [
    "xterm-256color",
    "xterm",
    "screen-256color",
    "tmux-256color",
];

fn advanced_field<'a>(
    layout: EditorLayout,
    label: &'static str,
    content: impl Into<View<'a>>,
) -> View<'a> {
    let width = if layout.narrow { 96.0 } else { 124.0 };
    row![
        caption(label).width(Length::Fixed(width)),
        container(content.into()).width(Fill),
    ]
    .spacing(10)
    .align_y(iced::Center)
    .width(Fill)
    .into()
}

fn advanced_card<'a>(fields: impl Into<View<'a>>) -> View<'a> {
    container(fields)
        .padding([12, 12])
        .width(Fill)
        .style(|theme| card(theme, LARGE_PANEL, 10))
        .into()
}

fn advanced<'a>(editor: &'a Editor, layout: EditorLayout) -> View<'a> {
    let draft = &editor.draft;
    let heartbeat = if draft.keepalive {
        format!("心跳 {} 秒", draft.keepalive_interval)
    } else {
        crate::i18n::localize("心跳已关闭")
    };
    let left_header = row![
        row![icon(Icon::Activity, MUTED, 16), heading("连接与心跳")]
            .spacing(8)
            .align_y(iced::Center),
        Space::new().width(Fill),
        caption(heartbeat),
    ]
    .align_y(iced::Center);
    let left_fields = column![
        advanced_field(
            layout,
            "连接超时（秒）",
            layout
                .entry(Field::ConnectTimeout, "15", &draft.connect_timeout)
                .width(Fill),
        ),
        advanced_field(
            layout,
            "认证超时（秒）",
            layout
                .entry(Field::AuthTimeout, "30", &draft.auth_timeout)
                .width(Fill),
        ),
        advanced_field(
            layout,
            "空闲断开（分钟）",
            layout
                .entry(Field::IdleTimeout, "0", &draft.idle_timeout)
                .width(Fill),
        ),
        advanced_field(
            layout,
            "",
            checkbox(draft.keepalive)
                .label(crate::i18n::localize("启用 SSH 心跳保活"))
                .on_toggle(|_| Message(Event::ToggleKeepalive)),
        ),
        advanced_field(
            layout,
            "心跳间隔（秒）",
            layout
                .entry(Field::KeepaliveInterval, "30", &draft.keepalive_interval)
                .width(Fill),
        ),
        advanced_field(
            layout,
            "失败次数",
            layout
                .entry(Field::KeepaliveCount, "3", &draft.keepalive_count)
                .width(Fill),
        ),
    ]
    .spacing(8)
    .width(Fill);
    let left = column![left_header, advanced_card(left_fields)]
        .spacing(8)
        .width(Fill);

    let terminal_summary = format!("{} · {}", draft.term_type, draft.encoding);
    let right_header = row![
        row![icon(Icon::Terminal, MUTED, 16), heading("终端")]
            .spacing(8)
            .align_y(iced::Center),
        Space::new().width(Fill),
        caption(terminal_summary),
    ]
    .align_y(iced::Center);
    let encoding_choices: Vec<String> = ENCODINGS.iter().map(|value| (*value).to_owned()).collect();
    let encoding = ui_pick_list(
        encoding_choices,
        Some(draft.encoding.clone()),
        |value: String| Message(Event::SelectEncoding(value)),
    )
    .padding(layout.input_padding());
    let backspace_choices: Vec<String> =
        BACKSPACES.iter().map(|value| (*value).to_owned()).collect();
    let backspace = ui_pick_list(
        backspace_choices,
        Some(draft.backspace.clone()),
        |value: String| Message(Event::SelectBackspace(value)),
    )
    .padding(layout.input_padding());
    let term_choices: Vec<String> = TERM_TYPES.iter().map(|value| (*value).to_owned()).collect();
    let term_type = ui_pick_list(
        term_choices,
        Some(draft.term_type.clone()),
        |value: String| Message(Event::SelectTermType(value)),
    )
    .padding(layout.input_padding());
    let startup = ui_editor(&editor.startup_editor)
        .placeholder(crate::i18n::localize("例如：cd /srv/app && tmux attach"))
        .on_action(|action| Message(Event::EditStartup(action)))
        .height(Length::Fixed(64.0));
    let env = ui_editor(&editor.env_editor)
        .placeholder("LANG=zh_CN.UTF-8\nTZ=Asia/Shanghai")
        .on_action(|action| Message(Event::EditEnv(action)))
        .height(Length::Fixed(76.0));
    let right_fields = column![
        advanced_field(layout, "终端编码", encoding),
        advanced_field(layout, "Backspace 发送", backspace),
        advanced_field(layout, "终端类型", term_type),
        advanced_field(
            layout,
            "图形转发",
            checkbox(draft.x11_forward)
                .label(crate::i18n::localize("启用 X11 图形转发"))
                .on_toggle(|_| Message(Event::ToggleX11)),
        ),
        advanced_field(layout, "启动命令", startup),
        advanced_field(layout, "环境变量", env),
    ]
    .spacing(8)
    .width(Fill);
    let right = column![
        right_header,
        advanced_card(right_fields),
        caption("通过 SSH env 请求发送；服务器 AcceptEnv 不允许的变量会被忽略。"),
    ]
    .spacing(8)
    .width(Fill);

    if layout.narrow {
        column![left, right].spacing(14).width(Fill).into()
    } else {
        row![left, right].spacing(20).width(Fill).into()
    }
}

fn hop_action<'a>(symbol: Icon) -> iced::widget::button::Button<'a, Message> {
    button(icon(symbol, MUTED, 14))
        .style(|theme, status| {
            if status == button::Status::Disabled {
                button::Style::default()
            } else {
                quiet(theme, status)
            }
        })
        .padding([4, 6])
}

fn route<'a>(library: &'a Library, editor: &'a Editor, layout: EditorLayout) -> View<'a> {
    let mode = editor.draft.route.mode;
    let enabled = editor.test.is_none() && !editor.saving;
    let tabs = row![
        tab_button(
            "直连",
            mode == Mode::Direct,
            enabled,
            Event::SelectRoute(Mode::Direct)
        ),
        tab_button(
            "SSH 跳板",
            mode == Mode::Ssh,
            enabled,
            Event::SelectRoute(Mode::Ssh)
        ),
        tab_button(
            "代理",
            mode == Mode::Proxy,
            enabled,
            Event::SelectRoute(Mode::Proxy)
        ),
    ]
    .spacing(if layout.narrow { 20 } else { 28 });
    let body = match mode {
        Mode::Direct => route_path(library, editor, false),
        Mode::Ssh => jump_chain(library, editor, layout, enabled),
        Mode::Proxy => proxy_fields(editor, layout, enabled),
    };
    column![tabs, divider(), body]
        .spacing(layout.vertical(10, 16))
        .width(Fill)
        .into()
}

fn route_path<'a>(library: &Library, editor: &Editor, via_ssh: bool) -> View<'a> {
    let mut path = vec![crate::i18n::localize("本机")];
    if via_ssh {
        path.extend(editor.draft.route.jumps.iter().map(|jump| match jump {
            Jump::Saved(id) => library.host(*id).map_or_else(
                || crate::i18n::localize("不可用的跳板"),
                |host| host.endpoint.address.clone(),
            ),
            Jump::Inline(hop) if !hop.address.trim().is_empty() => hop.address.trim().to_owned(),
            Jump::Inline(_) => crate::i18n::localize("SSH 跳板"),
        }));
    }
    let target = editor.draft.address.trim();
    path.push(if target.is_empty() {
        crate::i18n::localize("目标主机")
    } else {
        target.to_owned()
    });
    container(
        row![
            icon(if via_ssh { Icon::Split } else { Icon::Link }, MUTED, 15),
            raw_text(path.join(" → "))
                .width(Fill)
                .wrapping(text::Wrapping::WordOrGlyph)
        ]
        .align_y(iced::Center)
        .spacing(8),
    )
    .padding([10, 12])
    .width(Fill)
    .style(|theme| card(theme, FIELD, 8))
    .into()
}

fn jump_chain<'a>(
    library: &'a Library,
    editor: &'a Editor,
    layout: EditorLayout,
    enabled: bool,
) -> View<'a> {
    let draft = &editor.draft;
    let hops = &draft.route.jumps;
    let mut list = column![route_path(library, editor, true)]
        .spacing(8)
        .width(Fill);
    for (index, jump) in hops.iter().enumerate() {
        let result = editor.hop_results.get(index).copied().flatten();
        let color = result.map(|success| if success { SUCCESS } else { RED });
        let label = crate::i18n::localize(&format!("第 {} 跳", index + 1));
        let mut header = row![raw_text(label), Space::new().width(Fill)]
            .spacing(4)
            .align_y(iced::Center);
        if let Some(success) = result {
            header = header.push(
                caption(if success {
                    "连接成功"
                } else {
                    "连接失败"
                })
                .style(if success { SUCCESS } else { RED }.text_style()),
            );
        }
        header = header
            .push(hop_action(Icon::ChevronUp).on_press_maybe(
                (enabled && index > 0).then_some(Message(Event::MoveHop(index, false))),
            ))
            .push(hop_action(Icon::ChevronDown).on_press_maybe(
                (enabled && index + 1 < hops.len()).then_some(Message(Event::MoveHop(index, true))),
            ))
            .push(
                hop_action(Icon::Close)
                    .on_press_maybe(enabled.then_some(Message(Event::RemoveHop(index)))),
            );
        let fields = match jump {
            Jump::Inline(hop) => hop_fields(hop, layout, enabled),
            Jump::Saved(id) => {
                let account = library.host(*id).map_or_else(
                    || crate::i18n::localize("不可用的跳板"),
                    |host| format!("{} · {}", host.name, super::super::host_address(host, true)),
                );
                raw_text(account)
                    .wrapping(text::Wrapping::WordOrGlyph)
                    .into()
            }
        };
        list = list.push(
            container(column![header, fields].spacing(8))
                .padding([8, 12])
                .width(Fill)
                .style(move |theme| {
                    let mut style = card(theme, PANEL, 8);
                    if let Some(color) = color {
                        style.border.color = color.resolve(theme);
                        style.border.width = 1.0;
                    }
                    style
                }),
        );
    }

    if hops.len() >= MAX_HOPS {
        return list.push(caption("最多支持六台跳板。")).into();
    }
    let add = button(ui_text("添加 SSH 跳板"))
        .style(secondary)
        .padding([6, 10])
        .on_press_maybe(enabled.then_some(Message(Event::AddInlineHop)));
    let choices: Vec<_> = library
        .inventory
        .hosts
        .iter()
        .filter(|host| {
            Some(host.id) != draft.id
                && !hops
                    .iter()
                    .any(|jump| matches!(jump, Jump::Saved(id) if *id == host.id))
                && !host.has_route()
                && host.endpoint.auth != Auth::Password
                && crate::system::ssh::validate_hop(&host.endpoint)
        })
        .map(|host| HopChoice {
            id: host.id,
            label: format!(
                "{} · {}:{}",
                host.name, host.endpoint.address, host.endpoint.port
            ),
        })
        .collect();
    let mut actions = row![add].spacing(8).align_y(iced::Center);
    if !choices.is_empty() && enabled {
        let selected = editor
            .pending_hop
            .and_then(|id| choices.iter().find(|choice| choice.id == id).cloned());
        let add_saved = selected
            .as_ref()
            .map(|choice| Message(Event::AddHop(choice.id)));
        actions = actions
            .push(Space::new().width(Fill))
            .push(
                ui_pick_list(choices, selected, |choice: HopChoice| {
                    Message(Event::SelectHop(choice.id))
                })
                .placeholder(crate::i18n::localize("选择跳板主机")),
            )
            .push(
                button(ui_text("添加"))
                    .style(secondary)
                    .padding([6, 10])
                    .on_press_maybe(add_saved),
            );
    }
    list.push(actions).into()
}

fn hop_fields<'a>(hop: &'a HopDraft, layout: EditorLayout, enabled: bool) -> View<'a> {
    let id = hop.id;
    let entry = |field, placeholder, value: &'a str| {
        route_input(layout, placeholder, value, enabled, move |value| {
            Event::EditHop(id, field, value)
        })
    };
    let auth = ui_pick_list(
        [Auth::Password, Auth::IdentityFile],
        Some(hop.auth),
        move |auth| Message(Event::SelectHopAuth(id, auth)),
    )
    .padding(layout.input_padding());
    let credential = if hop.auth == Auth::IdentityFile {
        column![
            caption("私钥"),
            row![
                caption(if hop.private_key.is_some() || !hop.key_path.is_empty() {
                    "已选私钥"
                } else {
                    "尚未选择私钥"
                })
                .width(Fill),
                button(ui_text("选择私钥文件"))
                    .style(secondary)
                    .padding(layout.input_padding())
                    .on_press_maybe(enabled.then_some(Message(Event::ChooseHopPrivateKey(id)))),
            ]
            .spacing(8)
            .align_y(iced::Center),
        ]
        .spacing(4)
        .width(Fill)
        .into()
    } else {
        route_field(
            "密码",
            route_input(
                layout,
                if hop.secret_id.is_some() {
                    "已保存"
                } else {
                    "SSH 密码"
                },
                hop.password.expose(),
                enabled,
                move |value| Event::EditRoutePassword(Some(id), Secret::new(value)),
            )
            .secure(true),
        )
    };
    column![
        row![
            route_field(
                "主机地址",
                entry(RouteField::Address, "192.0.2.10", &hop.address)
            ),
            container(route_field(
                "端口",
                entry(RouteField::Port, "22", &hop.port)
            ))
            .width(86),
            route_field("用户", entry(RouteField::User, "SSH 用户名", &hop.user)),
        ]
        .spacing(10),
        row![
            container(route_field("认证方式", auth)).width(142),
            credential
        ]
        .spacing(10),
    ]
    .spacing(8)
    .into()
}

fn proxy_fields(editor: &Editor, layout: EditorLayout, enabled: bool) -> View<'_> {
    let proxy = &editor.draft.route.proxy;
    let entry = |field, placeholder, value| {
        route_input(layout, placeholder, value, enabled, move |value| {
            Event::EditProxy(field, value)
        })
    };
    let picker = ui_pick_list(
        [ProxyKind::Socks5, ProxyKind::Http],
        Some(proxy.kind),
        |kind| Message(Event::SelectProxyKind(kind)),
    )
    .padding(layout.input_padding());
    let password = route_input(
        layout,
        if proxy.secret_id.is_some() {
            "已保存"
        } else {
            "可留空"
        },
        proxy.password.expose(),
        enabled,
        |value| Event::EditRoutePassword(None, Secret::new(value)),
    )
    .secure(true);
    let mut password = row![password].align_y(iced::Center).spacing(4);
    if proxy.secret_id.is_some() {
        password = password.push(
            hop_action(Icon::Close)
                .on_press_maybe(enabled.then_some(Message(Event::ClearProxyPassword))),
        );
    }
    column![
        row![
            container(route_field("代理类型", picker)).width(122),
            route_field(
                "代理地址",
                entry(RouteField::Address, "proxy.example.com", &proxy.address)
            ),
            container(route_field(
                "代理端口",
                entry(RouteField::Port, "1080", &proxy.port)
            ))
            .width(96),
        ]
        .spacing(10),
        row![
            route_field("代理用户", entry(RouteField::User, "可留空", &proxy.user)),
            route_field("代理密码", password),
        ]
        .spacing(10),
    ]
    .spacing(12)
    .width(Fill)
    .into()
}

fn route_field<'a>(label: &'static str, content: impl Into<View<'a>>) -> View<'a> {
    column![caption(label), content.into()]
        .spacing(4)
        .width(Fill)
        .into()
}

fn route_input<'a>(
    layout: EditorLayout,
    placeholder: &str,
    value: &'a str,
    enabled: bool,
    on_input: impl Fn(String) -> Event + 'a,
) -> text_input::TextInput<'a, Message> {
    ui_input(placeholder, value)
        .style(input)
        .padding(layout.input_padding())
        .on_input_maybe(enabled.then_some(move |value| Message(on_input(value))))
}

fn tab(label: &'static str, tab: EditorTab, current: EditorTab) -> View<'static> {
    tab_button(label, tab == current, true, Event::SelectEditorTab(tab))
}

fn tab_button(label: &'static str, active: bool, enabled: bool, event: Event) -> View<'static> {
    column![
        button(ui_text(label).style(if active { TEXT } else { MUTED }.text_style()))
            .style(quiet)
            .padding([6, 0])
            .on_press_maybe(enabled.then_some(Message(event))),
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

#[derive(Clone, Copy)]
struct EditorLayout {
    height_progress: f32,
    narrow: bool,
}

impl EditorLayout {
    fn vertical(self, minimum: u16, preferred: u16) -> f32 {
        (f32::from(minimum) + f32::from(preferred - minimum) * self.height_progress).round()
    }

    fn input_padding(self) -> [f32; 2] {
        [self.vertical(4, 7), if self.narrow { 8.0 } else { 12.0 }]
    }

    fn section<'a>(
        self,
        title: &'static str,
        fields: impl IntoIterator<Item = View<'a>>,
    ) -> View<'a> {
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
        .spacing(self.vertical(4, 8))
        .width(Fill)
        .into()
    }

    fn field<'a>(self, title: &'static str, content: impl Into<View<'a>>) -> View<'a> {
        row![
            caption(title).width(if self.narrow { 63 } else { 76 }),
            content.into()
        ]
        .spacing(if self.narrow { 6 } else { 10 })
        .padding([self.vertical(2, 6), if self.narrow { 8.0 } else { 12.0 }])
        .align_y(iced::Center)
        .width(Fill)
        .into()
    }

    fn entry<'a>(
        self,
        field: Field,
        placeholder: &str,
        value: &str,
    ) -> text_input::TextInput<'a, Message> {
        ui_input(placeholder, value)
            .padding(self.input_padding())
            .style(editor_input)
            .on_input(move |value| Message(Event::EditField(field, value)))
    }
}

fn editor_input(theme: &Theme, status: text_input::Status) -> text_input::Style {
    let mut style = input(theme, status);
    style.background = EDITOR_FIELD.resolve(theme).into();
    if !matches!(status, text_input::Status::Focused { .. }) {
        style.border.width = 0.0;
    }
    style
}
