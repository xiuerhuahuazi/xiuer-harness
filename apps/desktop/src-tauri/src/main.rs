#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::{io, sync::Mutex};
use tauri::Manager;
use xiuer_desktop::DesktopRuntime;

fn main() {
    let app = tauri::Builder::default()
        .manage(xiuer_harness::AccessMode::default())
        .build(tauri::generate_context!())
        .expect("failed to start xiuer-harness");
    // Acquire the data-directory lock before the event loop creates the first window.
    let runtime = match DesktopRuntime::open(
        &app.path()
            .app_local_data_dir()
            .expect("missing local data directory"),
        &app.path()
            .resource_dir()
            .expect("missing resource directory"),
    ) {
        Ok(runtime) => runtime,
        Err(e) if e.kind() == io::ErrorKind::WouldBlock => return,
        Err(_) => {
            eprintln!("Unable to initialize the local runtime");
            std::process::exit(1);
        }
    };
    app.manage(Mutex::new(Some(runtime)));
    app.run(|app, event| {
        if matches!(event, tauri::RunEvent::Exit) {
            let state = app.state::<Mutex<Option<DesktopRuntime>>>();
            state.lock().unwrap_or_else(|e| e.into_inner()).take();
        }
    });
}
