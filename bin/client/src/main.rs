#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod business;
mod config;
mod desktop;
mod i18n;
mod shortcuts;
mod style;
mod system;

fn main() -> iced::Result {
    if let Some(result) = system::ssh::helper() {
        return match result {
            Ok(()) => Ok(()),
            Err(_) => std::process::exit(1),
        };
    }
    config::apply_gpu_mode();
    i18n::set_language(config::language());
    #[cfg(target_os = "linux")]
    let _debian_installation = match system::debian::start() {
        Ok(guard) => guard,
        Err(error) => {
            eprintln!("oShell: {error}");
            std::process::exit(1);
        }
    };
    #[cfg(any(windows, target_os = "macos"))]
    let _uninstall_guard = match system::uninstall::start() {
        Ok(guard) => guard,
        Err(error) => {
            eprintln!("oShell: {error}");
            std::process::exit(1);
        }
    };
    use system::logging::{self, Event};
    let _logs = logging::start();
    logging::record(Event::Started);
    let result = desktop::run();
    logging::record(if result.is_ok() {
        Event::Shutdown
    } else {
        Event::DesktopFailed
    });
    result
}
