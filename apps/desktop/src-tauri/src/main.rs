#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::{io, sync::Mutex};
use tauri::Manager;
use xiuer_desktop::{DesktopRuntime, builder, handle_event};

fn main() {
    let app = builder()
        .build(tauri::generate_context!())
        .expect("failed to start xiuer-harness");
    // Acquire the data-directory lock before the event loop creates the first window.
    let runtime = match DesktopRuntime::open_system(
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
    app.run(handle_event);
}
