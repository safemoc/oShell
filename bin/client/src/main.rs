#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod desktop;
mod hosts;
mod settings;

fn main() -> iced::Result {
    if let Some(result) = desktop::askpass::helper() {
        return match result {
            Ok(()) => Ok(()),
            Err(_) => std::process::exit(1),
        };
    }
    desktop::run()
}
