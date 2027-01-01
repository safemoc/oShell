use crate::style::control::button;
use iced::{
    Border, Center, Color, Element, Event, Fill, Font, Pixels, Point, Rectangle, Renderer, Shadow,
    Size, Theme, Vector,
    advanced::text::{self, Paragraph},
    color, mouse,
    widget::{
        Space, canvas, column, container, mouse_area, opaque, pick_list, pin, responsive, row,
        scrollable, sensor, stack,
        text::{LineHeight, Wrapping},
        tooltip,
    },
};

use super::{
    Applicability, CATEGORIES, Commands, Filter, Menu, Message, PickerAction, QUERY_ID, Snippet,
};
use crate::style::{
    self, ACCENT, FIELD, GOLD, Icon, MUTED, UiColor, caption, heading, icon, quiet, raw_caption,
    raw_heading, raw_text, secondary, selected, surface, ui_input, ui_text,
};

const PREVIEW: UiColor = UiColor::new(color!(0x1e1e21), color!(0xf2f4f8));
const BLUE_BAR: UiColor = UiColor::new(color!(0x17263b), color!(0xe9f1ff));
const ACTIVE: UiColor = style::ACCENT_SURFACE;

// Match the host-library's large workspace content card, not its individual host cards.
const WORKSPACE_PAD: u16 = 16;
const WORKSPACE_PAD_COMPACT: u16 = 12;
const TOOLBAR_HEIGHT: u16 = 32;

fn workspace_padding(compact: bool) -> u16 {
    if compact {
        WORKSPACE_PAD_COMPACT
    } else {
        WORKSPACE_PAD
    }
}

pub(super) fn render(state: &Commands) -> Element<'_, Message> {
    let narrow = state.width < 870.0;
    let (sidebar_width, listing_width) = style::panel::library_widths(state.width);
    let page = style::panel::workspace(row![
        sidebar(state, sidebar_width),
        style::panel::pane(listing(state, listing_width < 270.0, listing_width)),
        style::panel::pane(detail(state, narrow)),
    ]);
    sensor(page)
        .key("command-library")
        .anticipate(2)
        .on_show(|size| Message::Resize(size.width))
        .on_resize(|size| Message::Resize(size.width))
        .into()
}

pub(super) fn picker(state: &Commands, _width: f32) -> Element<'_, Message> {
    let mut list = column![].spacing(2).width(Fill);
    let visible = state.visible();
    for snippet in &visible {
        list = list.push(main_snippet_card(state, snippet, true));
    }
    if visible.is_empty() {
        list = list.push(caption("没有匹配的命令"));
    }
    let mut body = column![field("搜索命令", &state.query, Message::Search)]
        .spacing(8)
        .width(Fill)
        .height(Fill);
    if !state.picker_overlay_open() {
        if let Some(notice) = state.notice {
            body = body.push(caption(notice).size(style::type_size(style::Type::Small)));
        }
    }
    body = body.push(scrollable(list).height(Fill));
    let base = style::panel::pane(container(body).padding(12).width(Fill).height(Fill));
    let mut layers = stack![base, canvas(PickerCapture).width(Fill).height(Fill)];
    if let Some(id) = state.picker_context {
        layers = layers.push(picker_context_menu(state.picker_position, id));
    }
    if let Some(pending) = state.picker_pending {
        if let Some(snippet) = state.current().filter(|item| item.id == pending.id) {
            layers = layers.push(picker_parameter_modal(state, snippet, pending.action));
        }
    }
    layers.width(Fill).height(Fill).into()
}

// Same coordinate capture approach as the existing file-management context menu;
// the card's right-press event supplies the exact selected command identity.
struct PickerCapture;

impl canvas::Program<Message> for PickerCapture {
    type State = ();

    fn update(
        &self,
        _: &mut (),
        event: &Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<canvas::Action<Message>> {
        if matches!(
            event,
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right))
        ) {
            return Some(canvas::Action::publish(Message::PickerPosition(
                cursor.position_in(bounds)?,
            )));
        }
        None
    }

    fn draw(
        &self,
        _: &(),
        _: &Renderer,
        _: &Theme,
        _: Rectangle,
        _: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        vec![]
    }
}

fn picker_context_menu<'a>(at: Point, id: usize) -> Element<'a, Message> {
    stack![
        mouse_area(Space::new().width(Fill).height(Fill))
            .on_press(Message::PickerClose)
            .on_right_press(Message::PickerClose),
        responsive(move |bounds| {
            let margin = 6.0;
            let width = 164.0_f32.min((bounds.width - 2.0 * margin).max(0.0));
            let height = 112.0_f32.min((bounds.height - 2.0 * margin).max(0.0));
            let mut actions = column![].spacing(2).width(Fill);
            for (item, glyph) in [
                (PickerAction::Copy, Icon::Copy),
                (PickerAction::Paste, Icon::Clipboard),
                (PickerAction::Execute, Icon::Play),
            ] {
                actions = actions.push(
                    button(
                        row![
                            icon(glyph, MUTED, 15),
                            ui_text(item.label())
                                .style(style::TEXT.text_style())
                                .width(Fill),
                        ]
                        .spacing(8)
                        .align_y(Center),
                    )
                    .width(Fill)
                    .padding([4, 8])
                    .style(quiet)
                    .on_press(Message::PickerChoose(id, item)),
                );
            }
            let menu = container(scrollable(actions).height(iced::Shrink))
                .width(width)
                .max_height(height)
                .padding(5)
                .style(|t| {
                    style::card(t, style::PANEL, 9).shadow(Shadow {
                        color: Color::from_rgba(0.0, 0.0, 0.0, 0.35),
                        offset: Vector::new(0.0, 6.0),
                        blur_radius: 16.0,
                    })
                });
            pin(opaque(menu))
                .x(at
                    .x
                    .clamp(margin, (bounds.width - width - margin).max(margin)))
                .y(at
                    .y
                    .clamp(margin, (bounds.height - height - margin).max(margin)))
                .into()
        }),
    ]
    .width(Fill)
    .height(Fill)
    .into()
}

fn picker_parameter_modal<'a>(
    state: &'a Commands,
    snippet: &'a Snippet,
    operation: PickerAction,
) -> Element<'a, Message> {
    let has_parameters = !state.variables.is_empty();
    let title = if has_parameters {
        "填写命令参数"
    } else {
        "确认执行命令"
    };
    let confirmation = if operation == PickerAction::Execute {
        "确认执行"
    } else {
        operation.label()
    };
    stack![
        mouse_area(
            container(Space::new().width(Fill).height(Fill))
                .width(Fill)
                .height(Fill)
                .style(|t| surface(t, style::SCRIM, 0))
        )
        .on_press(Message::PickerCancel)
        .on_right_press(Message::PickerCancel),
        responsive(move |bounds| {
            let width = 352.0_f32.min((bounds.width - 12.0).max(0.0));
            let requested = if has_parameters { 360.0_f32 } else { 224.0_f32 };
            let height = requested.min((bounds.height - 12.0).max(0.0));
            let mut inputs = column![raw_heading(&snippet.name).wrapping(Wrapping::WordOrGlyph),]
                .spacing(8)
                .width(Fill);
            for (index, (name, value)) in state.variables.iter().enumerate() {
                inputs = inputs.push(
                    column![
                        raw_caption(name).size(style::type_size(style::Type::Small)),
                        field(name, value, move |value| Message::Variable(index, value)),
                    ]
                    .spacing(4),
                );
            }
            if operation == PickerAction::Execute {
                inputs = inputs.push(caption("此命令将在当前终端执行，请确认命令内容。"));
            }
            inputs = inputs.push(caption("完整命令")).push(
                container(
                    raw_text(state.preview(&snippet.command))
                        .font(Font::MONOSPACE)
                        .size(style::type_size(style::Type::Small))
                        .wrapping(Wrapping::WordOrGlyph),
                )
                .padding(8)
                .width(Fill)
                .style(|t| surface(t, PREVIEW, 6)),
            );
            let mut modal = column![
                heading(title).size(style::type_size(style::Type::Section)),
                scrollable(inputs).height(Fill),
            ]
            .spacing(8)
            .height(Fill)
            .width(Fill);
            if let Some(notice) = state.notice {
                modal = modal.push(caption(notice).size(style::type_size(style::Type::Small)));
            }
            modal = modal.push(
                row![
                    action("取消", Message::PickerCancel, true, false),
                    Space::new().width(Fill),
                    action(confirmation, Message::PickerConfirm, state.ready(), true),
                ]
                .spacing(8)
                .align_y(Center),
            );
            let panel = container(modal)
                .padding(12)
                .width(width)
                .height(height)
                .clip(true)
                .style(|t| {
                    style::card(t, style::PANEL, 12).shadow(Shadow {
                        color: Color::from_rgba(0.0, 0.0, 0.0, 0.35),
                        offset: Vector::new(0.0, 6.0),
                        blur_radius: 16.0,
                    })
                });
            container(opaque(panel))
                .center_x(Fill)
                .center_y(Fill)
                .into()
        }),
    ]
    .width(Fill)
    .height(Fill)
    .into()
}

fn sidebar(state: &Commands, width: f32) -> Element<'_, Message> {
    use style::panel as layout;
    let compact = layout::navigation_compact(width);
    let nav = |label: String, symbol, filter| {
        let count = state
            .snippets
            .iter()
            .filter(|s| state.scope(s, filter) && state.applicable(s, filter))
            .count();
        let active = state.filter == filter;
        let label_text = if active {
            raw_heading(label)
        } else {
            raw_text(label)
        }
        .width(Fill)
        .wrapping(Wrapping::WordOrGlyph);
        let content = row![
            container(icon(
                symbol,
                if active { ACCENT } else { MUTED },
                layout::NAV_ICON_SIZE
            ))
            .width(layout::NAV_ICON_SIZE)
            .height(layout::NAV_ICON_SIZE)
            .center_x(layout::NAV_ICON_SIZE)
            .center_y(layout::NAV_ICON_SIZE),
            label_text,
            layout::navigation_badge(count, active)
        ]
        .spacing(layout::navigation_row_spacing(compact))
        .align_y(Center);
        layout::navigation_item(content, compact, active, Some(Message::Filter(filter)))
    };
    let header =
        |name: &'static str| layout::navigation_header(style::section_heading(name), compact);
    let mut groups = column![layout::navigation_header(
        row![
            style::section_heading("分组").width(Fill),
            tooltip(
                iced::widget::button(
                    container(icon(Icon::Plus, MUTED, 14))
                        .width(Fill)
                        .height(Fill)
                        .center_x(Fill)
                        .center_y(Fill)
                )
                .width(layout::NAV_ACTION_SIZE)
                .height(layout::NAV_ACTION_SIZE)
                .padding(0)
                .style(|theme, status| {
                    let mut skin = quiet(theme, status);
                    skin.border.radius = 6.0.into();
                    skin
                })
                .on_press(Message::Group),
                container(caption("新建分组"))
                    .padding(5)
                    .style(|t| surface(t, FIELD, 5)),
                tooltip::Position::Bottom,
            ),
        ]
        .align_y(Center),
        compact
    )]
    .spacing(layout::NAV_ITEM_GAP);
    for (index, name) in state.groups.iter().enumerate() {
        groups = groups.push(nav(name.clone(), Icon::Folder, Filter::Group(index)));
    }
    let mut categories = column![
        header("内置模板"),
        nav(
            crate::i18n::localize("全部模板"),
            Icon::Tools,
            Filter::Templates
        )
    ]
    .spacing(layout::NAV_ITEM_GAP);
    for (index, name) in CATEGORIES.iter().enumerate() {
        categories = categories.push(nav(
            crate::i18n::localize(name),
            Icon::Tools,
            Filter::Category(index),
        ));
    }
    let snippets = column![
        header("命令片段"),
        nav(crate::i18n::localize("全部片段"), Icon::Code, Filter::All),
        nav(crate::i18n::localize("收藏"), Icon::Star, Filter::Favorites),
        nav(
            crate::i18n::localize("最近使用"),
            Icon::Clock,
            Filter::Recent
        )
    ]
    .spacing(layout::NAV_ITEM_GAP);
    let navigation =
        scrollable(column![snippets, groups, categories].spacing(layout::NAV_SECTION_GAP))
            .height(Fill);
    let navigation = if compact {
        navigation.direction(scrollable::Direction::Vertical(
            scrollable::Scrollbar::new()
                .width(4)
                .scroller_width(4)
                .spacing(4),
        ))
    } else {
        navigation
    };
    layout::navigation_pane(navigation, width)
}

fn title(state: &Commands) -> String {
    match state.filter {
        Filter::Library => crate::i18n::localize("命令库"),
        Filter::All => crate::i18n::localize("全部片段"),
        Filter::Favorites => crate::i18n::localize("收藏"),
        Filter::Recent => crate::i18n::localize("最近使用"),
        Filter::Group(group) => state.groups[group].clone(),
        Filter::Templates => crate::i18n::localize("全部模板"),
        Filter::Category(cat) => crate::i18n::localize(CATEGORIES[cat]),
    }
}

fn listing(state: &Commands, narrow: bool, width: f32) -> Element<'_, Message> {
    let items = state.visible();
    let mut list = column![].spacing(2).width(Fill);
    if items.is_empty() {
        let (name, hint) = if !state.query.trim().is_empty() {
            ("没有匹配的命令", "试试其他关键词。")
        } else {
            ("还没有命令片段", "新建片段，或从内置模板另存。")
        };
        list = list.push(
            container(
                column![
                    heading(name),
                    caption(hint).size(style::type_size(style::Type::Body))
                ]
                .spacing(7),
            )
            .padding(9),
        );
    }
    for s in &items {
        list = list.push(main_snippet_card(state, s, false));
    }
    let count = caption(format!("{} 个", items.len())).size(style::type_size(style::Type::Body));
    let controls = row![
        column![
            raw_heading(truncate(&title(state), if narrow { 6 } else { 11 })).size(if narrow {
                17
            } else {
                20
            }),
            count
        ]
        .spacing(3)
        .width(Fill),
        icon_button(Icon::More, "列表选项", Message::Menu(Menu::List), MUTED),
        button(
            row![
                icon(Icon::Plus, style::ON_PRIMARY, 13),
                heading("新建")
                    .size(style::type_size(style::Type::Body))
                    .style(|_| iced::widget::text::Style {
                        color: Some(style::ON_PRIMARY)
                    })
            ]
            .spacing(4)
            .align_y(Center)
        )
        .compact()
        .padding([4, 8])
        .style(style::primary)
        .on_press(Message::New),
    ]
    .align_y(Center)
    .spacing(5);
    let tiny = width < 220.0;
    let search = ui_input(if tiny { "搜索" } else { "搜索命令" }, &state.query)
        .id(QUERY_ID)
        .size(style::type_size(style::Type::Body))
        .width(Fill)
        .padding([0, 2])
        .on_input(Message::Search)
        .style(style::inline_input);
    let mut searchbar = row![].align_y(Center).spacing(4);
    if !tiny {
        searchbar = searchbar.push(icon(Icon::Search, MUTED, 13));
    }
    let searchbar = searchbar
        .push(search)
        .push_optional((!tiny && !state.query.is_empty()).then(|| {
            icon_button(
                Icon::Close,
                "清除搜索",
                Message::Search(String::new()),
                MUTED,
            )
        }))
        .align_y(Center);
    let searchbar = container(
        container(searchbar)
            .width(Fill)
            .height(Fill)
            .align_y(Center),
    )
    .padding([0, if tiny { 6 } else { 10 }])
    .height(f32::from(TOOLBAR_HEIGHT))
    .width(Fill)
    .style(|t| surface(t, FIELD, 8));
    let toolbar = row![searchbar, system_filter(state.system_filter, tiny)]
        .spacing(if tiny { 4 } else { 8 })
        .align_y(Center)
        .width(Fill);
    let mut content = column![controls, toolbar].spacing(8);
    if state.menu == Some(Menu::List) {
        content = content.push(bar(row![
            plain(
                if state.sort {
                    "恢复默认排序"
                } else {
                    "按名称排序"
                },
                Message::Sort
            ),
            plain("关闭", Message::Dismiss),
        ]
        .spacing(6)));
    }
    let list = scrollable(list)
        .height(Fill)
        .direction(scrollable::Direction::Vertical(
            scrollable::Scrollbar::new()
                .width(4)
                .scroller_width(4)
                .spacing(3),
        ));
    container(content.push(list))
        .padding(workspace_padding(narrow))
        .width(width)
        .height(Fill)
        .into()
}

const MAIN_COMMAND_CARD_MIN_HEIGHT: f32 = 64.0;
const MAIN_COMMAND_CARD_PAD_Y: u16 = 6;
const MAIN_COMMAND_CARD_PAD_X: u16 = 8;
const MAIN_COMMAND_ROW_GAP: u16 = 2;

fn main_card_rows(font_size: f32, meta_size: f32, line_height: f32) -> (f32, f32, f32) {
    let body = (font_size * line_height).ceil().max(16.0);
    let meta = (meta_size * line_height).ceil().max(14.0);
    let height = (2.0 * body
        + meta
        + 2.0 * f32::from(MAIN_COMMAND_CARD_PAD_Y)
        + 2.0 * f32::from(MAIN_COMMAND_ROW_GAP))
    .max(MAIN_COMMAND_CARD_MIN_HEIGHT);
    (body, meta, height)
}

fn shaped_width(value: &str, font: Font, size: f32) -> f32 {
    <Renderer as text::Renderer>::Paragraph::with_text(text::Text {
        content: value,
        bounds: Size::INFINITE,
        size: Pixels(size),
        line_height: style::line_height(),
        font,
        align_x: text::Alignment::Left,
        align_y: iced::alignment::Vertical::Top,
        shaping: text::Shaping::Advanced,
        wrapping: Wrapping::None,
    })
    .min_width()
}

fn elide_line(value: &str, width: f32, font: Font, size: f32) -> String {
    if shaped_width(value, font, size) <= width {
        return value.to_owned();
    }
    if shaped_width("…", font, size) > width {
        return String::new();
    }
    let mut boundaries: Vec<_> = value.char_indices().map(|(index, _)| index).collect();
    boundaries.push(value.len());
    let fit = boundaries.partition_point(|&index| {
        shaped_width(&format!("{}…", &value[..index]), font, size) <= width
    });
    format!("{}…", &value[..boundaries[fit.saturating_sub(1)]])
}

fn command_first_line(command: &str) -> String {
    let mut lines = command.lines();
    let first = lines.next().unwrap_or_default();
    if lines.next().is_some() {
        format!("{first}…")
    } else {
        first.to_owned()
    }
}

/// The main library's cards always have three single-line rows and identical
/// height at the current typography. The terminal picker keeps its existing cards.
fn main_snippet_card<'a>(
    state: &'a Commands,
    s: &'a Snippet,
    picker: bool,
) -> Element<'a, Message> {
    let typography = crate::config::typography();
    let font = typography.font();
    let title_font = Font {
        weight: iced::font::Weight::Semibold,
        ..font
    };
    let body_size = style::type_size(style::Type::Body);
    let meta_size = style::type_size(style::Type::Small);
    let (body_height, meta_height, card_height) =
        main_card_rows(body_size, meta_size, typography.line_height);
    let name = s.name.clone();
    let command = command_first_line(&s.command);
    let category = if s.builtin {
        crate::i18n::localize(state.category(s))
    } else {
        state.category(s).to_owned()
    };
    let os = crate::i18n::localize(s.applicability.label());
    let favorite = s.favorite;
    let selected_card = state.selected == Some(s.id);
    let id = s.id;
    let content = responsive(move |bounds| {
        let title_width = (bounds.width - if favorite { 16.0 } else { 0.0 }).max(0.0);
        let title = raw_heading(elide_line(&name, title_width, title_font, body_size))
            .size(body_size)
            .wrapping(Wrapping::None)
            .width(Fill);
        let top = row![title]
            .push_optional(favorite.then(|| icon(Icon::Star, GOLD, 12)))
            .spacing(4)
            .align_y(Center)
            .width(Fill);
        let preview = raw_caption(elide_line(&command, bounds.width, font, body_size))
            .size(body_size)
            .wrapping(Wrapping::None)
            .width(Fill);
        let os_width = (shaped_width(&os, font, meta_size).ceil() + 1.0)
            .min(bounds.width)
            .max(0.0);
        let category_width = (bounds.width - os_width - 8.0).max(0.0);
        let category = raw_caption(elide_line(&category, category_width, font, meta_size))
            .size(meta_size)
            .wrapping(Wrapping::None)
            .width(Fill);
        let os_label = container(
            raw_caption(elide_line(&os, os_width, font, meta_size))
                .size(meta_size)
                .wrapping(Wrapping::None),
        )
        .width(os_width)
        .align_x(iced::alignment::Horizontal::Right);
        let metadata = row![category, os_label]
            .spacing(8)
            .width(Fill)
            .align_y(Center);
        container(
            column![
                container(top)
                    .height(body_height)
                    .width(Fill)
                    .align_y(Center)
                    .clip(true),
                container(preview)
                    .height(body_height)
                    .width(Fill)
                    .align_y(Center)
                    .clip(true),
                container(metadata)
                    .height(meta_height)
                    .width(Fill)
                    .align_y(Center)
                    .clip(true),
            ]
            .spacing(f32::from(MAIN_COMMAND_ROW_GAP))
            .width(Fill),
        )
        .width(Fill)
        .height(Fill)
        .align_y(Center)
        .clip(true)
        .into()
    })
    .height(Fill);
    if picker {
        // Use MouseArea rather than wrapping a native button: the button captures
        // the first left press before MouseArea can recognize a double click.
        return mouse_area(
            container(content)
                .width(Fill)
                .height(card_height)
                .padding([MAIN_COMMAND_CARD_PAD_Y, MAIN_COMMAND_CARD_PAD_X])
                .style(move |theme| {
                    let skin = if selected_card {
                        selected(theme, iced::widget::button::Status::Active)
                            .with_background(ACTIVE.resolve(theme))
                    } else {
                        quiet(theme, iced::widget::button::Status::Active)
                            .with_background(FIELD.resolve(theme))
                    };
                    container::Style {
                        text_color: Some(skin.text_color),
                        background: skin.background,
                        border: Border {
                            radius: 8.0.into(),
                            ..skin.border
                        },
                        ..container::Style::default()
                    }
                }),
        )
        .interaction(mouse::Interaction::Pointer)
        .on_press(Message::PickerSelect(id))
        .on_double_click(Message::PickerDoubleClick(id))
        .on_right_press(Message::PickerOpen(id))
        .into();
    }
    iced::widget::button(content)
        .width(Fill)
        .height(card_height)
        .padding([MAIN_COMMAND_CARD_PAD_Y, MAIN_COMMAND_CARD_PAD_X])
        .on_press(Message::Select(id))
        .style(move |theme, status| {
            let mut skin = if selected_card {
                selected(theme, status).with_background(ACTIVE.resolve(theme))
            } else {
                let quiet = quiet(theme, status);
                if status == iced::widget::button::Status::Active {
                    quiet.with_background(FIELD.resolve(theme))
                } else {
                    quiet
                }
            };
            skin.border.radius = 8.0.into();
            skin
        })
        .into()
}

fn detail(state: &Commands, narrow: bool) -> Element<'_, Message> {
    let mut content = column![].spacing(10).width(Fill);
    if let Some(group) = &state.group_name {
        content = content
            .push(heading("新建分组").size(style::type_size(style::Type::Title)))
            .push(field("分组名称", group, Message::GroupName).on_submit(Message::Save))
            .push(form_buttons());
    } else if let Some(d) = &state.draft {
        content = content
            .push(
                heading(if d.id.is_some() {
                    "编辑命令片段"
                } else {
                    "新建命令片段"
                })
                .size(style::type_size(style::Type::Title)),
            )
            .push(
                caption(format!("分组：{} · 仅当前会话", state.groups[d.group]))
                    .size(style::type_size(style::Type::Body)),
            )
            .push(field("名称", &d.name, Message::Name))
            .push(caption("适用系统").size(style::type_size(style::Type::Small)))
            .push(applicability_editor(d.applicability))
            .push(field(
                "用途说明（可选）",
                &d.description,
                Message::Description,
            ))
            .push(
                style::ui_editor(&d.command)
                    .height(170)
                    .placeholder(crate::i18n::localize("输入命令，变量可写成 {{name}}"))
                    .on_action(Message::Command),
            )
            .push(form_buttons());
    } else if let Some(s) = state.current() {
        let symbol = if s.favorite { GOLD } else { MUTED };
        content = content.push(
            row![
                raw_heading(&s.name)
                    .size(style::type_size(style::Type::Title))
                    .width(Fill),
                icon_button(
                    Icon::Star,
                    if s.favorite { "取消收藏" } else { "收藏" },
                    Message::Favorite,
                    symbol
                ),
                icon_button(Icon::More, "片段选项", Message::Menu(Menu::Detail), MUTED),
            ]
            .spacing(8)
            .align_y(Center),
        );
        if state.menu == Some(Menu::Detail) {
            content = content.push(bar(row![plain("另存为片段", Message::Duplicate),]
                .push_optional((!s.builtin).then(|| plain("编辑", Message::Edit)))
                .spacing(6)));
        }
        if s.builtin {
            content = content.push(
                container(
                    row![
                        icon(Icon::Tools, ACCENT, 15),
                        heading("内置模板只读；另存后可修改。")
                            .size(style::type_size(style::Type::Body)),
                    ]
                    .spacing(8)
                    .align_y(Center),
                )
                .padding([7, 10])
                .width(Fill)
                .style(|t| surface(t, BLUE_BAR, 6)),
            );
        }
        content = content.push(
            row![caption("适用系统"), caption(s.applicability.label()),]
                .spacing(8)
                .align_y(Center),
        );
        if !s.description.is_empty() {
            content =
                content.push(raw_caption(&s.description).size(style::type_size(style::Type::Body)));
        }
        content = content
            .push(caption("命令").size(style::type_size(style::Type::Small)))
            .push(style::panel::card(
                container(
                    raw_text(&s.command)
                        .size(style::type_size(style::Type::Body))
                        .wrapping(Wrapping::WordOrGlyph),
                )
                .width(Fill)
                .height(if narrow { 120 } else { 184 })
                .padding([style::SPACE_SM, style::SPACE_MD]),
                style::FIELD,
                12.0,
            ));
        if !state.variables.is_empty() {
            content = content.push(
                caption("变量 · 填写后可查看完整命令").size(style::type_size(style::Type::Small)),
            );
            for (index, (name, value)) in state.variables.iter().enumerate() {
                let idx = index;
                content = content.push(
                    row![
                        raw_heading(name)
                            .size(style::type_size(style::Type::Body))
                            .width(72),
                        field(name, value, move |v| Message::Variable(idx, v)),
                    ]
                    .align_y(Center)
                    .spacing(8),
                );
            }
        }
        content = content
            .push(Space::new().height(4))
            .push(
                row![
                    heading("完整命令").size(style::type_size(style::Type::Small)),
                    caption("填入不执行；执行需再确认。")
                        .size(style::type_size(style::Type::Small))
                ]
                .spacing(10)
                .align_y(Center),
            )
            .push(
                container(
                    raw_text(state.preview(&s.command))
                        .size(style::type_size(style::Type::Body))
                        .wrapping(Wrapping::WordOrGlyph),
                )
                .padding([10, 12])
                .width(Fill)
                .style(|t| surface(t, PREVIEW, 6)),
            );
        let target = button(
            row![
                icon(Icon::Terminal, MUTED, 14),
                caption(if state.use_new_local {
                    "新建本地终端"
                } else {
                    state
                        .current_terminal
                        .as_ref()
                        .map_or("当前终端不可用", |(_, title)| title.as_str())
                })
                .size(style::type_size(style::Type::Small)),
                icon(Icon::ChevronDown, MUTED, 12),
            ]
            .spacing(4)
            .align_y(Center),
        )
        .style(quiet)
        .padding([4, 5])
        .on_press(Message::Menu(Menu::Target));
        let buttons = row![
            action("复制", Message::Copy, state.ready(), false),
            action(
                "填入终端",
                Message::TerminalAction(false),
                state.ready(),
                false
            ),
            action(
                "终端执行",
                Message::TerminalAction(true),
                state.ready(),
                true
            ),
        ]
        .spacing(5);
        content = if narrow {
            content.push(target).push(buttons)
        } else {
            content.push(row![target, Space::new().width(Fill), buttons].align_y(Center))
        };
        if state.armed {
            content = content.push(bar(row![
                caption("确认在上方选定的本地终端执行？").width(Fill),
                plain("取消", Message::Dismiss),
                action("确认执行", Message::ConfirmRun, true, true),
            ]
            .spacing(6)
            .align_y(Center)));
        }
        if state.menu == Some(Menu::Target) {
            content = content.push(bar(row![
                action(
                    "当前本地终端",
                    Message::Target(false),
                    state.current_terminal.is_some(),
                    false
                ),
                plain("新建本地终端", Message::Target(true)),
            ]
            .spacing(6)));
        }
    } else {
        content = content.push(
            container(
                column![
                    icon(Icon::Code, MUTED, 28),
                    heading("没有选中的命令"),
                    caption("选择左边的片段，或新建一条。")
                        .size(style::type_size(style::Type::Body)),
                ]
                .align_x(Center)
                .spacing(9),
            )
            .center_x(Fill)
            .padding([54, 0]),
        );
    }
    if let Some(notice) = state.notice.or(state
        .store_failed
        .then_some("本地存储不可用，本次修改不会保存"))
    {
        content = content.push(caption(notice).size(style::type_size(style::Type::Body)));
    }
    container(scrollable(content).height(Fill))
        .padding(workspace_padding(narrow))
        .height(Fill)
        .width(Fill)
        .into()
}

fn system_choice<'a>(label: &'static str, active: bool, message: Message) -> Element<'a, Message> {
    button(
        container(
            ui_text(label)
                .size(style::type_size(style::Type::Small))
                .wrapping(Wrapping::None),
        )
        .center_x(Fill)
        .height(20)
        .align_y(Center),
    )
    .width(80)
    .padding([4, 4])
    .style(move |theme, status| {
        if active {
            selected(theme, status)
        } else {
            quiet(theme, status)
        }
    })
    .on_press(message)
    .into()
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct SystemOption(Option<Applicability>);

impl std::fmt::Display for SystemOption {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&crate::i18n::localize(
            self.0.map_or("全部", Applicability::label),
        ))
    }
}

fn system_filter<'a>(current: Option<Applicability>, tiny: bool) -> Element<'a, Message> {
    let options = [
        SystemOption(None),
        SystemOption(Some(Applicability::Windows)),
        SystemOption(Some(Applicability::Linux)),
        SystemOption(Some(Applicability::Macos)),
        SystemOption(Some(Applicability::Universal)),
    ];
    let label = SystemOption(current).to_string();
    let font_size = style::type_size(style::Type::Small).min(12.0);
    let width = if tiny { 76 } else { 100 };
    // Native popup provides real keyboard/mouse selection; its selected-label text is
    // drawn separately because Iced's PickList hardcodes left alignment.
    let native = style::ui_pick_list(options, Some(SystemOption(current)), |option| {
        Message::SystemFilter(option.0)
    })
    .width(Fill)
    .padding([8, 4])
    .text_size(font_size)
    .text_line_height(LineHeight::Absolute(Pixels(16.0)))
    .handle(pick_list::Handle::Arrow {
        size: Some(Pixels(9.0)),
    })
    .style(|t, status| {
        let mut skin = pick_list::default(t, status);
        let opened = matches!(status, pick_list::Status::Opened { .. });
        skin.text_color = Color::TRANSPARENT;
        skin.placeholder_color = Color::TRANSPARENT;
        skin.handle_color = if opened {
            ACCENT.resolve(t)
        } else {
            MUTED.resolve(t)
        };
        skin.background = FIELD.resolve(t).into();
        skin.border = Border {
            color: if opened {
                ACCENT.resolve(t)
            } else {
                style::BORDER.resolve(t)
            },
            width: 1.0,
            radius: 8.0.into(),
        };
        skin
    });
    stack![
        native,
        container(raw_text(label).size(font_size).wrapping(Wrapping::None))
            .width(Fill)
            .height(Fill)
            .align_x(Center)
            .align_y(Center),
    ]
    .width(width)
    .height(f32::from(TOOLBAR_HEIGHT))
    .into()
}

fn applicability_editor<'a>(current: Applicability) -> Element<'a, Message> {
    let mut choices = row![].spacing(4);
    for system in Applicability::ALL {
        choices = choices.push(system_choice(
            system.label(),
            current == system,
            Message::Applicability(system),
        ));
    }
    choices.wrap().into()
}

fn form_buttons<'a>() -> Element<'a, Message> {
    row![
        action("保存", Message::Save, true, true),
        plain("取消", Message::Dismiss)
    ]
    .spacing(7)
    .into()
}

fn field<'a>(
    label: &str,
    value: &str,
    on_input: impl Fn(String) -> Message + 'a,
) -> iced::widget::text_input::TextInput<'a, Message> {
    ui_input(label, value)
        .width(Fill)
        .padding([7, 9])
        .size(style::type_size(style::Type::Body))
        .style(style::input)
        .on_input(on_input)
}

fn icon_button<'a>(
    symbol: Icon,
    label: &'a str,
    msg: Message,
    tone: UiColor,
) -> Element<'a, Message> {
    tooltip(
        button(icon(symbol, tone, 15))
            .compact()
            .padding(4)
            .style(quiet)
            .on_press(msg),
        container(caption(label).size(style::type_size(style::Type::Small)))
            .padding(5)
            .style(|t| surface(t, FIELD, 5)),
        tooltip::Position::Bottom,
    )
    .into()
}

fn action<'a>(label: &'a str, msg: Message, enabled: bool, accent: bool) -> Element<'a, Message> {
    button(ui_text(label).size(style::type_size(style::Type::Body)))
        .padding([6, 8])
        .style(if accent { style::primary } else { secondary })
        .on_press_maybe(enabled.then_some(msg))
        .into()
}

fn plain<'a>(label: &'a str, msg: Message) -> Element<'a, Message> {
    action(label, msg, true, false)
}

fn bar<'a>(content: impl Into<Element<'a, Message>>) -> Element<'a, Message> {
    container(content)
        .width(Fill)
        .padding(5)
        .style(|t| surface(t, PREVIEW, 6))
        .into()
}

fn truncate(value: &str, max: usize) -> String {
    let mut chars = value.chars();
    let mut result: String = chars.by_ref().take(max).collect();
    if chars.next().is_some() {
        result.push('…');
    }
    result
}

trait OptionalRow<'a> {
    fn push_optional(self, child: Option<impl Into<Element<'a, Message>>>) -> Self;
}

impl<'a> OptionalRow<'a> for iced::widget::Row<'a, Message> {
    fn push_optional(self, child: Option<impl Into<Element<'a, Message>>>) -> Self {
        if let Some(child) = child {
            self.push(child)
        } else {
            self
        }
    }
}

#[cfg(test)]
mod main_card_tests {
    use super::*;

    #[test]
    fn card_height_is_uniform_and_scales_for_typography() {
        assert_eq!(main_card_rows(13.0, 11.0, 1.2), (16.0, 14.0, 64.0));
        assert!(main_card_rows(20.0, 17.0, 1.4).2 > MAIN_COMMAND_CARD_MIN_HEIGHT);
        assert_eq!(command_first_line("short"), "short");
        assert_eq!(command_first_line("first\nsecond"), "first…");
    }

    #[test]
    fn card_elides_by_actual_font_width_and_preserves_utf8() {
        let font = Font::MONOSPACE;
        let size = 13.0;
        let command = "echo very long 中文🙂 input";
        let width = shaped_width("echo very…", font, size) + 0.25;
        let shown = elide_line(command, width, font, size);
        assert!(shown.ends_with('…'));
        assert!(command.starts_with(shown.trim_end_matches('…')));
        assert!(shaped_width(&shown, font, size) <= width);
        assert_eq!(elide_line(command, 0.0, font, size), "");
    }
}
