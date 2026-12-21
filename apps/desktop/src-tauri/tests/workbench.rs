//! Run the bundled React UI and the real command handler on the OS main thread.
#[cfg(not(debug_assertions))]
fn main() {}

#[cfg(debug_assertions)]
fn main() {
    use std::{env, fs, sync::Mutex, thread};
    use tauri::Manager;
    use xiuer_desktop::{DesktopRuntime, builder, handle_event};

    let data = env::temp_dir().join(format!("xiuer-webview-{}", std::process::id()));
    fs::create_dir(&data).unwrap();
    let runtime = DesktopRuntime::open(&data, &data).unwrap();
    let app = builder()
        .manage(Mutex::new(Some(runtime)))
        .setup(|app| {
            let window = app.get_webview_window("main").unwrap();
            let handle = app.handle().clone();
            thread::spawn(move || {
                let result =
                    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| smoke(window)));
                handle.exit(i32::from(result.is_err()));
            });
            Ok(())
        })
        .build(tauri::generate_context!())
        .unwrap();
    let status = app.run_return(handle_event);
    fs::remove_file(data.join("instance.lock")).unwrap();
    fs::remove_dir(data).unwrap();
    assert_eq!(status, 0);
    println!(
        "PASS  Native workbench, real IPC and adapter, refresh, cancellation, Pi SDK, model switch and consent gate."
    );
}

#[cfg(debug_assertions)]
fn smoke(window: tauri::WebviewWindow) {
    use std::{
        sync::mpsc,
        thread,
        time::{Duration, Instant},
    };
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
}
