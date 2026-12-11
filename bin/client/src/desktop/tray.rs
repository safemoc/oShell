use super::{Message, WindowAction, app_icon};

const ICON: &[u8] = include_bytes!("../../assets/icons/32.png");
const NAME: &str = env!("CARGO_PKG_NAME");

#[cfg(target_os = "linux")]
struct Tray {
    icon: ksni::Icon,
    events: iced::futures::channel::mpsc::Sender<Message>,
}

#[cfg(target_os = "linux")]
impl ksni::Tray for Tray {
    fn id(&self) -> String {
        NAME.into()
    }

    fn title(&self) -> String {
        NAME.into()
    }

    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        vec![self.icon.clone()]
    }

    fn activate(&mut self, _: i32, _: i32) {
        let _ = self.events.try_send(Message::Window(WindowAction::Restore));
    }

    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        vec![
            ksni::menu::StandardItem {
                label: format!("显示 {NAME}"),
                activate: Box::new(|tray: &mut Self| tray.activate(0, 0)),
                ..Default::default()
            }
            .into(),
        ]
    }
}

#[cfg(target_os = "linux")]
pub(super) fn events() -> impl iced::futures::Stream<Item = Message> {
    use ksni::TrayMethods;

    iced::stream::channel(1, async |events| {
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
        if let Ok(_handle) = (Tray { icon, events }).spawn().await {
            std::future::pending::<()>().await;
        }
    })
}

#[cfg(any(windows, target_os = "macos"))]
pub(super) fn start(tray: &mut Option<tray_icon::TrayIcon>) -> iced::Task<Message> {
    use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};

    let pixels = app_icon(ICON);
    let (width, height) = pixels.dimensions();
    let Ok(icon) = Icon::from_rgba(pixels.into_raw(), width, height) else {
        return iced::Task::none();
    };
    let (sender, receiver) = iced::futures::channel::mpsc::unbounded();
    TrayIconEvent::set_event_handler(Some(move |event| {
        if let TrayIconEvent::Click {
            button: MouseButton::Left,
            button_state: MouseButtonState::Up,
            ..
        } = event
        {
            let _ = sender.unbounded_send(WindowAction::Restore);
        }
    }));
    *tray = TrayIconBuilder::new()
        .with_icon(icon)
        .with_tooltip(NAME)
        .with_menu_on_left_click(false)
        .build()
        .ok();
    iced::Task::run(receiver, Message::Window)
}
