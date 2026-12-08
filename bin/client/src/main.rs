#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod business;
mod config;
mod desktop;
mod style;
mod system;

fn main() -> iced::Result {
    if let Some(result) = system::ssh::helper() {
        return match result {
            Ok(()) => Ok(()),
            Err(_) => std::process::exit(1),
        };
    }
    desktop::run()
}
