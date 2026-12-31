use super::{Files, Kind, Message};
use crate::style::{self, BORDER, Icon, MUTED, RED, TEXT, icon, quiet, raw_text, ui_text};
use iced::{
    Color, Element, Event, Fill, Point, Rectangle, Renderer, Shadow, Task, Theme, Vector, mouse,
    widget::{
        Space, canvas, column, container, mouse_area, opaque, pin, responsive, row, rule,
        scrollable, stack,
    },
};
use std::path::PathBuf;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Target {
    Local(PathBuf),
    Remote(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Action {
    Open,
    CopyName,
    CopyPath,
    Download,
    Rename,
    Delete,
}

struct MenuData {
    name: String,
    path: String,
    kind: Kind,
    actions: Vec<Action>,
}
impl Files {
    pub(crate) fn dismiss_context(&mut self) -> bool {
        self.context_menu.take().is_some()
    }

    fn context_data(&self, target: &Target) -> Option<MenuData> {
        use Action::*;
        let (name, path, kind, editable, browse, downloadable) = match target {
            Target::Local(path)
                if self.remote.is_none() && self.selected.as_ref() == Some(path) =>
            {
                let e = self
                    .listing
                    .as_ref()?
                    .entries
                    .iter()
                    .find(|entry| &entry.path == path)?;
                (
                    e.name.clone(),
                    path.to_string_lossy().into_owned(),
                    e.kind,
                    self.editable_local_entry().is_some(),
                    !self.loading && !self.editing_local && !self.sftp.transferring,
                    false,
                )
            }
            Target::Remote(path)
                if self.remote.is_some() && self.sftp.selected.as_ref() == Some(path) =>
            {
                let e = self.sftp.context_entry(path)?;
                (
                    e.name.clone(),
                    e.path.clone(),
                    e.kind,
                    self.sftp.can_transfer() && e.kind != Kind::Other,
                    self.sftp.can_browse(),
                    self.sftp.can_transfer()
                        && matches!(e.kind, Kind::File | Kind::Folder)
                        && !self.loading
                        && !self.editing_local,
                )
            }
            _ => return None,
        };
        let mut actions = vec![];
        if browse && kind == Kind::Folder {
            actions.push(Open);
        }
        actions.extend([CopyName, CopyPath]);
        if downloadable {
            actions.push(Download);
        }
        if editable {
            actions.extend([Rename, Delete]);
        }
        Some(MenuData {
            name,
            path,
            kind,
            actions,
        })
    }

    pub(super) fn open_context(&mut self, target: Target) {
        self.dismiss_context();
        match &target {
            Target::Local(path)
                if self.remote.is_none()
                    && self
                        .listing
                        .as_ref()
                        .is_some_and(|l| l.entries.iter().any(|entry| &entry.path == path)) =>
            {
                self.selected = Some(path.clone());
                self.local_action = None;
            }
            Target::Remote(path)
                if self.remote.is_some() && self.sftp.context_entry(path).is_some() =>
            {
                self.sftp.select(path.clone())
            }
            _ => return,
        }
        if self.context_data(&target).is_some() {
            self.context_menu = Some(target);
        }
    }

    pub(super) fn pick_context(&mut self, action: Action) -> Task<Message> {
        let Some(target) = self.context_menu.take() else {
            return Task::none();
        };
        let Some(data) = self
            .context_data(&target)
            .filter(|d| d.actions.contains(&action))
        else {
            return Task::none();
        };
        use Action::*;
        match action {
            CopyName => iced::clipboard::write(data.name),
            CopyPath => iced::clipboard::write(data.path),
            Open => self.update(match target {
                Target::Local(path) => Message::Go(path),
                Target::Remote(path) => Message::RemoteGo(path),
            }),
            Rename => self.update(match target {
                Target::Local(_) => Message::OpenRename,
                Target::Remote(_) => Message::RemoteOpenRename,
            }),
            Delete => self.update(match target {
                Target::Local(_) => Message::OpenDelete,
                Target::Remote(_) => Message::RemoteOpenDelete,
            }),
            Download => self.update(Message::Download),
        }
    }

    pub(super) fn context_layer<'a>(&self, base: Element<'a, Message>) -> Element<'a, Message> {
        let base = stack![base, canvas(Capture).width(Fill).height(Fill)];
        let Some(data) = self
            .context_menu
            .as_ref()
            .and_then(|t| self.context_data(t))
        else {
            return base.into();
        };
        base.push(menu(self.context_position, data)).into()
    }
}

struct Capture;
impl canvas::Program<Message> for Capture {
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
            return Some(canvas::Action::publish(Message::ContextPosition(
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

fn menu(at: Point, data: MenuData) -> Element<'static, Message> {
    use Action::*;
    stack![
        mouse_area(Space::new().width(Fill).height(Fill))
            .on_press(Message::ContextClose)
            .on_right_press(Message::ContextClose),
        responsive(move |bounds| {
            let divider = || {
                container(rule::horizontal(1).style(|theme| rule::Style {
                    color: BORDER.resolve(theme),
                    radius: 0.0.into(),
                    fill_mode: rule::FillMode::Full,
                    snap: true,
                }))
                .padding([3, 5])
            };
            let mut items = column![
                container(
                    row![
                        icon(
                            if data.kind == Kind::Folder {
                                Icon::Folder
                            } else {
                                Icon::Notebook
                            },
                            MUTED,
                            15
                        ),
                        raw_text(data.name.clone())
                            .size(12)
                            .style(MUTED.text_style())
                            .wrapping(iced::widget::text::Wrapping::None)
                            .width(Fill),
                    ]
                    .spacing(8)
                    .align_y(iced::Center)
                )
                .clip(true)
                .padding([6, 8]),
                divider()
            ]
            .spacing(1);
            for action in data.actions.iter().copied() {
                if action == Rename {
                    items = items.push(divider());
                }
                let (label, glyph) = match action {
                    Open => ("打开目录", Icon::Folder),
                    CopyName => ("复制名称", Icon::Copy),
                    CopyPath => ("复制路径", Icon::Clipboard),
                    Download => ("下载", Icon::Download),
                    Rename => ("重命名", Icon::Pencil),
                    Delete => ("删除", Icon::Trash),
                };
                let danger = action == Delete;
                items = items.push(
                    style::control::button(
                        row![
                            icon(glyph, if danger { RED } else { MUTED }, 15),
                            ui_text(label)
                                .style(if danger { RED } else { TEXT }.text_style())
                                .width(Fill),
                        ]
                        .spacing(9)
                        .align_y(iced::Center),
                    )
                    .padding([5, 8])
                    .width(Fill)
                    .style(quiet)
                    .on_press(Message::ContextPick(action)),
                );
            }
            let margin = 6.0;
            let width = 216.0_f32.min((bounds.width - margin * 2.0).max(0.0));
            let height = (68.0 + data.actions.len() as f32 * 34.0)
                .min((bounds.height - margin * 2.0).max(0.0));
            let panel = container(scrollable(items).height(iced::Shrink))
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
            pin(opaque(panel))
                .x(at
                    .x
                    .clamp(margin, (bounds.width - width - margin).max(margin)))
                .y(at
                    .y
                    .clamp(margin, (bounds.height - height - margin).max(margin)))
                .into()
        })
    ]
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn right_click_selects_exact_entry_and_mutation_needs_confirmation() {
        let temp = tempfile::tempdir().unwrap();
        let folder = temp.path().join("demo");
        let file = temp.path().join("sample.txt");
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(&file, "fixture").unwrap();
        let mut state = Files::default();
        state.path = temp.path().to_owned();
        state.listing = Some(crate::system::transfer::list(temp.path()).unwrap());
        state.open_context(Target::Local(folder.clone()));
        assert_eq!(
            state
                .context_data(&Target::Local(folder.clone()))
                .unwrap()
                .actions,
            [
                Action::Open,
                Action::CopyName,
                Action::CopyPath,
                Action::Rename,
                Action::Delete
            ]
        );
        state.open_context(Target::Local(file.clone()));
        assert_eq!(state.selected.as_ref(), Some(&file));
        assert!(
            !state
                .context_data(&Target::Local(file.clone()))
                .unwrap()
                .actions
                .contains(&Action::Open)
        );
        drop(state.pick_context(Action::Delete));
        assert!(matches!(
            state.local_action,
            Some(super::super::LocalAction::Delete)
        ));
        assert!(file.exists());
        drop(state.update(Message::CancelLocalAction));
        state.open_context(Target::Local(file.clone()));
        state.bind_terminal(Some(1));
        assert!(!state.dismiss_context());
        drop(state.pick_context(Action::Delete));
        assert!(file.exists());
        assert!(state.local_action.is_none());
    }
}
