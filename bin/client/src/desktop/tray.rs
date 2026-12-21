use iced::futures::channel::mpsc;

use super::{APP_NAME, Message, Page, WindowAction, app_icon, terminal};

const ICON: &[u8] = include_bytes!("../../assets/icons/32.png");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Action {
    Show,
    Open(Page),
    NewTerminal,
    Quit,
    Ready(bool),
}

const MENU: &[Option<(&str, Action)>] = &[
    Some(("显示 oShell", Action::Show)),
    None,
    Some(("主机库", Action::Open(Page::Hosts))),
    Some(("新建本地终端", Action::NewTerminal)),
    Some(("文件管理", Action::Open(Page::Files))),
    Some(("设置", Action::Open(Page::Settings))),
    None,
    Some(("退出 oShell", Action::Quit)),
];

impl Action {
    pub(super) fn run(self) -> iced::Task<Message> {
        let message = match self {
            Self::Quit => return iced::exit(),
            Self::Ready(_) => return iced::Task::none(),
            Self::Show => return WindowAction::Restore.run(),
            Self::Open(page) => Message::ShowPage(page),
            Self::NewTerminal => Message::Terminal(terminal::Message::Open),
        };
        WindowAction::Restore.run().chain(iced::Task::done(message))
    }
}

#[cfg(target_os = "linux")]
struct Tray {
    icon: ksni::Icon,
    events: mpsc::UnboundedSender<Action>,
}

#[cfg(target_os = "linux")]
impl ksni::Tray for Tray {
    fn id(&self) -> String {
        APP_NAME.into()
    }

    fn title(&self) -> String {
        APP_NAME.into()
    }

    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        vec![self.icon.clone()]
    }

    fn activate(&mut self, _: i32, _: i32) {
        let _ = self.events.unbounded_send(Action::Show);
    }

    fn watcher_online(&self) {
        let _ = self.events.unbounded_send(Action::Ready(true));
    }

    fn watcher_offline(&self, _: ksni::OfflineReason) -> bool {
        let _ = self.events.unbounded_send(Action::Ready(false));
        true
    }

    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        MENU.iter()
            .map(|entry| match *entry {
                None => ksni::MenuItem::Separator,
                Some((label, action)) => ksni::menu::StandardItem {
                    label: crate::i18n::localize(label),
                    activate: Box::new(move |tray: &mut Self| {
                        let _ = tray.events.unbounded_send(action);
                    }),
                    ..Default::default()
                }
                .into(),
            })
            .collect()
    }
}

#[cfg(target_os = "linux")]
pub(super) fn events() -> impl iced::futures::Stream<Item = Message> {
    use iced::futures::StreamExt;
    use ksni::TrayMethods;

    let (events, receiver) = mpsc::unbounded();
    receiver
        .take_until(async move {
            let pixels = app_icon(ICON);
            let (width, height) = pixels.dimensions();
            let mut data = pixels.into_raw();
            // StatusNotifierItem uses ARGB in network byte order.
            for pixel in data.chunks_exact_mut(4) {
                pixel.rotate_right(1);
            }
            let icon = ksni::Icon {
                width: width as i32,
                height: height as i32,
                data,
            };
            // A desktop without a status notifier host can still run the main window.
            let ready = events.clone();
            if let Ok(_handle) = (Tray { icon, events }).spawn().await {
                let _ = ready.unbounded_send(Action::Ready(true));
                std::future::pending::<()>().await;
            }
        })
        .map(Message::Tray)
}

#[cfg(any(windows, target_os = "macos"))]
pub(super) fn start(tray: &mut Option<tray_icon::TrayIcon>) -> iced::Task<Message> {
    use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
    use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};

    let pixels = app_icon(ICON);
    let (width, height) = pixels.dimensions();
    let Ok(icon) = Icon::from_rgba(pixels.into_raw(), width, height) else {
        return iced::Task::none();
    };
    let (sender, receiver) = mpsc::unbounded();
    let menu = Menu::new();
    let mut actions = Vec::new();
    for &entry in MENU {
        if let Some((label, action)) = entry {
            let item = MenuItem::new(crate::i18n::localize(label), true, None);
            if menu.append(&item).is_ok() {
                actions.push((item.id().clone(), action));
            }
        } else {
            let _ = menu.append(&PredefinedMenuItem::separator());
        }
    }
    let menu_sender = sender.clone();
    MenuEvent::set_event_handler(Some(move |event: MenuEvent| {
        if let Some((_, action)) = actions.iter().find(|(id, _)| id == event.id()) {
            let _ = menu_sender.unbounded_send(*action);
        }
    }));
    TrayIconEvent::set_event_handler(Some(move |event| {
        if let TrayIconEvent::Click {
            button: MouseButton::Left,
            button_state: MouseButtonState::Up,
            ..
        } = event
        {
            let _ = sender.unbounded_send(Action::Show);
        }
    }));
    *tray = TrayIconBuilder::new()
        .with_icon(icon)
        .with_tooltip(APP_NAME)
        .with_menu(Box::new(menu))
        .with_menu_on_left_click(false)
        .build()
        .ok();
    iced::Task::batch([
        iced::Task::done(Message::Tray(Action::Ready(tray.is_some()))),
        iced::Task::run(receiver, Message::Tray),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;
    use iced::futures::{StreamExt, executor::block_on};
    use iced_runtime::{Action as Effect, task, window::Action as Window};

    #[test]
    fn quit_exits_without_restoring_the_window() {
        let mut actions = task::into_stream(Action::Quit.run()).unwrap();
        assert!(matches!(block_on(actions.next()), Some(Effect::Exit)));
    }

    #[test]
    fn new_terminal_restores_and_focuses_before_opening_a_fresh_tab() {
        let mut actions = task::into_stream(Action::NewTerminal.run()).unwrap();
        let Some(Effect::Window(Window::GetLatest(reply))) = block_on(actions.next()) else {
            panic!("expected main window lookup");
        };
        let id = iced::window::Id::unique();
        reply.send(Some(id)).unwrap();
        assert!(matches!(
            block_on(actions.next()),
            Some(Effect::Window(Window::Minimize(window, false))) if window == id
        ));
        assert!(matches!(
            block_on(actions.next()),
            Some(Effect::Window(Window::GainFocus(window))) if window == id
        ));
        assert!(matches!(
            block_on(actions.next()),
            Some(Effect::Output(Message::Terminal(terminal::Message::Open)))
        ));
    }
}
