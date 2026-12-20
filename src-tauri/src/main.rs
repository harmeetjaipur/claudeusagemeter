// Hide the console window in release builds on Windows.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod alerts;
mod app;
mod chatgpt;
mod cli;
mod forecast;
mod gpu;
mod history;
mod hook;
mod icon;
mod sessions;
mod system;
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
    let mut args = std::env::args().skip(1);
    match args.next().as_deref() {
        Some("--hook") => std::process::exit(hook::run()),
        Some("--prompt-hook") => std::process::exit(cli::prompt_hook()),
        Some("--json") => std::process::exit(cli::json()),
        Some("--check") => std::process::exit(cli::check(args.next())),
        Some("--install-hook") => report(hook::install()),
        Some("--uninstall-hook") => report(hook::uninstall()),
        _ => app::run(),
    }
}
