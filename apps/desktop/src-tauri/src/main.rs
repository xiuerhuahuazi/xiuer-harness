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
            rfd::MessageDialog::new()
                .set_title("无法打开本机工作台")
                .set_level(rfd::MessageLevel::Error)
                .set_description("请检查应用数据目录权限、磁盘空间和版本。如果 history 下有 pre-v2.sqlite3，请先备份整个 history 并按升级说明恢复，勿覆盖原文件。")
                .show();
            std::process::exit(1);
        }
    };
    app.manage(Mutex::new(Some(runtime)));
    app.run(handle_event);
}
