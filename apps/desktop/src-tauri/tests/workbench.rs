//! Run the bundled React UI and the real command handler on the OS main thread.
#[cfg(not(debug_assertions))]
fn main() {}

#[cfg(debug_assertions)]
fn main() {
    use std::{fs, sync::Mutex, thread};
    use tauri::Manager;
    use xiuer_desktop::{DesktopRuntime, builder, handle_event};

    let data = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../target")
        .canonicalize()
        .unwrap()
        .join(format!("xiuer-webview-{}", std::process::id()));
    fs::create_dir(&data).unwrap();
    let runtime = DesktopRuntime::open(&data, &data).unwrap();
    let reopen = data.clone();
    let app = builder()
        .manage(Mutex::new(Some(runtime)))
        .setup(move |app| {
            let window = app.get_webview_window("main").unwrap();
            let handle = app.handle().clone();
            thread::spawn(move || {
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    smoke(window, &reopen)
                }));
                handle.exit(i32::from(result.is_err()));
            });
            Ok(())
        })
        .build(tauri::generate_context!())
        .unwrap();
    let status = app.run_return(handle_event);
    fs::remove_dir_all(data).unwrap();
    assert_eq!(status, 0);
    println!(
        "PASS  Native workbench, real IPC and adapter, refresh, cancellation, Pi SDK, model switch, consent gate and offline history recovery."
    );
}

#[cfg(debug_assertions)]
fn smoke(window: tauri::WebviewWindow, data: &std::path::Path) {
    use std::{
        sync::mpsc,
        thread,
        time::{Duration, Instant},
    };
    use tauri::Manager;
    use xiuer_desktop::DesktopRuntime;
    let wait = |query: &str| {
        let start = Instant::now();
        loop {
            let (tx, rx) = mpsc::channel();
            window
                .eval_with_callback(format!("Boolean({query})"), move |value| {
                    let _ = tx.send(value);
                })
                .unwrap();
            // WebKit queues scripts without retaining callbacks until the first page load.
            if rx.recv_timeout(Duration::from_secs(3)).as_deref() == Ok("true") {
                return;
            }
            assert!(
                start.elapsed() < Duration::from_secs(15),
                "waiting for {query}"
            );
            thread::sleep(Duration::from_millis(35));
        }
    };
    let click = |selector: &str| {
        let element = format!("document.querySelector('{selector}')");
        wait(&format!("{element} && !{element}.disabled"));
        window.eval(format!("{element}.click()")).unwrap();
    };
    let type_text = |text: &str| {
        let value = serde_json::to_string(text).unwrap();
        wait("document.querySelector('textarea')");
        window.eval(format!(r#"(() => {{
            const field = document.querySelector("textarea");
            field.focus();
            Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, "value").set.call(field, {value});
            field.dispatchEvent(new Event("input", {{bubbles:true}}));
        }})()"#)).unwrap();
        wait(&format!(
            "document.querySelector('textarea')?.value === {value}"
        ));
    };
    let send = ".send[aria-label=\"发送\"]";
    let stop = ".send[aria-label=\"停止模拟\"]";
    click(".start-actions button:last-child");
    type_text("/retry");
    window.eval(r#"(() => {
        const field = document.querySelector("textarea");
        for (const options of [{isComposing:true}, {shiftKey:true}]) {
            const e = new KeyboardEvent("keydown", {key:"Enter", bubbles:true, cancelable:true, ...options});
            if (!field.dispatchEvent(e)) throw new Error("Unexpected submit");
        }
        document.body.dataset.inputChecked = "yes";
    })()"#).unwrap();
    wait("document.body.dataset.inputChecked && !document.querySelector('.user')");
    click(send);
    wait(
        "document.querySelector('.progress')?.textContent.includes('重试') && document.querySelector('.assistant p')",
    );
    window.eval("location.reload()").unwrap();
    let completed = r#"!document.body?.dataset.inputChecked && document.querySelectorAll('.user').length === 1 &&
        document.querySelectorAll('.assistant').length === 1 && !document.querySelector('.progress') &&
        document.querySelector('.assistant p')?.textContent === '这是离线模拟回复。请求已通过本机管道完成。'"#;
    wait(completed);
    type_text("/wait");
    click(send);
    wait("document.querySelector('.progress')?.textContent.includes('正在模拟')");
    type_text("原会话草稿");
    click("nav .new");
    wait("document.querySelector('.resume')");
    type_text("另一个会话");
    wait("document.querySelector('.send')?.disabled");
    click(".resume");
    wait("document.querySelector('textarea')?.value === '原会话草稿'");
    click(stop);
    wait("document.querySelector('.outcome')?.textContent.includes('停止')");
    click(".session:not([aria-current])");
    wait("document.querySelector('textarea')?.value === '另一个会话'");
    click(send);
    wait("document.querySelector('.assistant p') && !document.querySelector('.progress')");
    window
        .eval("document.body.dataset.inputChecked = 'yes'; location.reload()")
        .unwrap();
    wait(completed);
    wait("document.querySelector('.user p')?.textContent === '另一个会话'");
    click(".toolbar button.mode");
    click("[data-model=\"sdk-fixture\"]");
    wait("document.querySelector('.toolbar button.mode')?.textContent.includes('Pi SDK')");
    click("dialog [aria-label=\"关闭\"]");
    wait(
        "document.querySelectorAll('.user').length === 1 && document.querySelector('textarea')?.value === ''",
    );
    type_text("/project-command");
    click(send);
    wait(
        "document.querySelector('.assistant:last-of-type p')?.textContent === '这是 Pi SDK 离线模拟回复。' && !document.querySelector('.progress')",
    );
    click(".toolbar button.mode");
    click("[data-model=\"gpt-5-mini\"]");
    wait(
        "document.querySelector('.disclosure')?.textContent.includes('提示词') && document.querySelector('.disclosure button')?.disabled",
    );
    click("dialog [aria-label=\"关闭\"]");
    type_text("未授权内容");
    wait("document.querySelector('.send')?.disabled && !document.querySelector('.user')");
    click(".toolbar button.mode");
    click(".settings-tabs button:nth-child(2)");
    wait(
        "document.querySelector('.history-settings code')?.textContent.endsWith('history') && document.querySelector('.history-settings')?.textContent.includes('主动清除')",
    );
    click("dialog [aria-label=\"关闭\"]");

    // Dispose the entire Rust service, including the SQLite connection, then reload the WebView.
    let state = window.state::<std::sync::Mutex<Option<DesktopRuntime>>>();
    {
        let mut host = state.lock().unwrap();
        drop(host.take());
        *host = Some(DesktopRuntime::open(data, data).unwrap());
    }
    window
        .eval("document.body.dataset.beforeRestart = 'yes'; location.reload()")
        .unwrap();
    wait(
        "!document.body?.dataset.beforeRestart && document.querySelectorAll('.session').length === 3 && document.querySelector('textarea')?.value === ''",
    );
    window.eval(r#"(async () => {
        const call = request => window.__TAURI_INTERNALS__.invoke("workbench", { request });
        const index = await call({ command:"workspace.list" });
        const workspaceId = index.data.projects[0].workspaceId;
        const list = await call({ command:"session.list", workspaceId });
        const rows = list.data.sessions;
        const selected = rows.find(s => s.title === "另一个会话");
        const opened = await call({ command:"session.open", workspaceId, sessionId:selected.sessionId });
        const page = await call({ command:"session.list", workspaceId, cursor:rows[0].sessionId });
        if (rows.length === 3 && page.data.sessions.length === 2 && page.data.nextCursor === null &&
            opened.data.messages.length === 4 && opened.data.model === "sdk-fixture" &&
            selected.updatedAt && selected.status === "completed") document.body.dataset.restored = "ok";
    })()"#).unwrap();
    wait("document.body.dataset.restored === 'ok'");
    click(".session[title=\"另一个会话\"]");
    wait(
        "document.querySelector('.toolbar button.mode')?.textContent.includes('Pi SDK') && document.querySelectorAll('.user').length === 2 && document.querySelectorAll('.assistant').length === 2",
    );
    click(".session[title=\"/retry\"]");
    wait(
        "document.querySelector('.user p')?.textContent === '/retry' && document.querySelectorAll('.user').length === 1",
    );
    click(".session[title=\"另一个会话\"]");
    wait(
        "document.querySelectorAll('.assistant').length === 2 && !document.querySelector('.progress')",
    );
    click(".top-bar button[aria-label=\"会话详情\"]");
    wait(
        "document.querySelector('.clear-history') && !document.querySelector('.clear-history').disabled",
    );
}
