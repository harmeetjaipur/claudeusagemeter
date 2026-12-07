// Hide the console window in release builds on Windows.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod history;
mod hook;
mod icon;
mod usage;

fn report(result: Result<String, String>) -> ! {
    match result {
        Ok(msg) => {
            println!("{msg}");
            std::process::exit(0)
        }
        Err(msg) => {
            eprintln!("{msg}");
            std::process::exit(1)
        }
    }
}

fn main() {
    usage::migrate_legacy_data();
    match std::env::args().nth(1).as_deref() {
        Some("--hook") => std::process::exit(hook::run()),
        Some("--install-hook") => report(hook::install()),
        Some("--uninstall-hook") => report(hook::uninstall()),
        _ => app::run(),
    }
}
