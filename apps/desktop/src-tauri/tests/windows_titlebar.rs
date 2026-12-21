#![cfg(windows)]

use std::{
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};
use tauri::{Manager, WebviewWindow};

const TIMEOUT: Duration = Duration::from_secs(20);

fn wait_for(description: &str, mut ready: impl FnMut() -> bool) {
    let start = Instant::now();
    while !ready() {
        assert!(
            start.elapsed() < TIMEOUT,
            "timed out waiting for {description}"
        );
        thread::sleep(Duration::from_millis(50));
    }
}

// Exercise the bundled UI through WebView2, including the local IPC permission checks.
fn click(window: &WebviewWindow, label: &str) {
    let selector =
        format!(r#"document.querySelector('.window-controls button[aria-label="{label}"]')"#);
    wait_for(label, || {
        let (send, receive) = mpsc::channel();
        let probe = format!(
            r#"(() => {{
            const button = {selector};
            if (!button) return false;
            const r = button.getBoundingClientRect();
            return button.contains(document.elementFromPoint(r.x + r.width / 2, r.y + r.height / 2));
        }})()"#
        );
        window
            .eval_with_callback(probe, move |value| {
                let _ = send.send(value);
            })
            .unwrap();
        receive.recv_timeout(TIMEOUT).unwrap() == "true"
    });
    window.eval(format!("{selector}.click()")).unwrap();
}

#[test]
fn windows_caption_controls_the_native_window() {
    let (ready, main) = mpsc::channel();
    let (exit, closed) = mpsc::channel();
    let host = thread::spawn(move || {
        let app = tauri::Builder::default()
            .any_thread()
            .manage(xiuer_harness::AccessMode::default())
            .setup(move |app| {
                ready.send(app.get_webview_window("main").unwrap()).unwrap();
                Ok(())
            })
            .build(tauri::generate_context!())
            .unwrap();
        let code = app.run_return(|_, _| {});
        exit.send(code).unwrap();
    });

    let window = main.recv_timeout(TIMEOUT).unwrap();
    assert!(!window.is_decorated().unwrap());
    assert!(window.is_resizable().unwrap());
    click(&window, "最大化");
    wait_for("maximize", || window.is_maximized().unwrap());
    click(&window, "还原");
    wait_for("restore", || !window.is_maximized().unwrap());
    click(&window, "最小化");
    wait_for("minimize", || window.is_minimized().unwrap());
    window.unminimize().unwrap();
    wait_for("unminimize", || !window.is_minimized().unwrap());
    click(&window, "关闭窗口");
    assert_eq!(closed.recv_timeout(TIMEOUT).unwrap(), 0);
    host.join().unwrap();
}
