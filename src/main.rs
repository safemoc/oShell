#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod desktop;
mod hosts;
mod settings;

fn main() -> iced::Result {
    desktop::run()
}
