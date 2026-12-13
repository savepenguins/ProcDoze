#![windows_subsystem = "windows"]

mod audio;
mod config;
mod dashboard;
mod engine;
mod language;
mod panel;
mod process;
mod service;
mod startup;
mod tray;

fn settings() -> std::path::PathBuf {
    std::env::current_exe()
        .unwrap()
        .with_file_name("settings.json")
}

fn main() {
    match std::env::args().nth(1).as_deref() {
        Some("--audio-guard") => audio::guard::run(),
        Some("--close-tray") => std::process::exit(i32::from(!unsafe { tray::close_for_update() })),
        Some("--check") => std::process::exit(service::check()),
        Some("--service") => service::dispatch(),
        Some("--tray") if startup::enabled(None) != Some(false) => tray::run(false),
        Some("--tray") => {}
        Some("--compat") => std::process::exit(i32::from(process::topology().is_err())),
        Some("--ready") => std::process::exit(i32::from(!service::ready())),
        Some(cmd @ ("--commit" | "--init" | "--enable" | "--disable" | "--start")) => {
            std::process::exit(i32::from(!startup::admin(cmd)))
        }
        None => tray::run(true),
        _ => std::process::exit(2),
    }
}
