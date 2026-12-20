#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    tauri::Builder::default()
        .manage(xiuer_harness::AccessMode::default())
        .run(tauri::generate_context!())
        .expect("failed to start xiuer-harness");
}
