#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod commands;

use cleanzo_engine::{Config, Engine};
use cleanzo_platform::folders::Folders;
use tauri::{Emitter, Manager};
use tracing_appender::rolling::{RollingFileAppender, Rotation};

fn main() {
    tauri::Builder::default()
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
            let handle = app.handle().clone();
            let engine = Engine::open(Config {
                folders: Folders::current()?,
                data_dir,
                confine: None,
                sink: Box::new(move |p| {
                    let _ = handle.emit("job", p);
                }),
            })?;
            let background = engine.clone();
            std::thread::spawn(move || {
                if let Err(e) = background.observe_apps() {
                    tracing::warn!(error = %e, "could not record installed apps");
                }
            });
            app.manage(engine);
            Ok(())
        })
        .invoke_handler(commands::handler())
        .run(tauri::generate_context!())
        .expect("Cleanzo could not start");
}
