#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod commands;

use cleanzo_engine::{Config, Engine};
use cleanzo_platform::{folders::Folders, shell};
use std::sync::Arc;
use tauri::{Emitter, Manager, WindowEvent};
use tracing_appender::rolling::{RollingFileAppender, Rotation};

/// Without this the app would just not appear, with no hint why.
fn cannot_start(e: &dyn std::fmt::Display) -> ! {
    tracing::error!(error = %e, "could not start");
    shell::alert(&format!("Cleanzo could not start. No files were changed.\n\n{e}"));
    std::process::exit(1)
}

fn main() {
    let run = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _, _| {
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.unminimize();
                let _ = w.set_focus();
            }
        }))
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let data_dir = app.path().app_local_data_dir()?;
            if let Ok(files) = RollingFileAppender::builder()
                .rotation(Rotation::DAILY)
                .filename_prefix("cleanzo")
                .filename_suffix("log")
                .max_log_files(5)
                .build(data_dir.join("app-logs"))
            {
                let _ = tracing_subscriber::fmt().with_ansi(false).with_writer(files).try_init();
            }
            std::panic::set_hook(Box::new(|p| tracing::error!("{p}")));
            let handle = app.handle().clone();
            let engine = Engine::open(Config {
                folders: Folders::current().unwrap_or_else(|e| cannot_start(&e)),
                data_dir,
                confine: None,
                sink: Box::new(move |p| {
                    let _ = handle.emit("job", p);
                }),
            })
            .unwrap_or_else(|e| cannot_start(&e));
            let background = engine.clone();
            std::thread::spawn(move || {
                if let Err(e) = background.observe_apps() {
                    tracing::warn!(error = %e, "could not record installed apps");
                }
            });
            app.manage(engine);
            Ok(())
        })
        .on_window_event(|window, event| {
            // Closing in the middle of a cleanup would be safe, but it would look like a crash.
            if let WindowEvent::CloseRequested { api, .. } = event
                && window.state::<Arc<Engine>>().is_changing_files()
            {
                api.prevent_close();
                let _ = window.emit("busy", ());
            }
        })
        .invoke_handler(commands::handler())
        .run(tauri::generate_context!());
    if let Err(e) = run {
        cannot_start(&e);
    }
}
