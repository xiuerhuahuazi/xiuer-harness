//! Run the bundled React UI and the real command handler on the OS main thread.
#[cfg(debug_assertions)]
mod native;

fn main() {
    use std::{fs, sync::Mutex, thread};
    use tauri::Manager;
    use xiuer_desktop::{DesktopRuntime, builder, handle_event};

    // Explicit developer-only check. Normal cargo test never contacts a model service.
    let read = std::env::args().any(|arg| arg == "--local-qwen-read");
    let approval = std::env::args().any(|arg| arg == "--local-qwen-approval");
    let ordinary = std::env::args().any(|arg| arg == "--local-qwen-recovery");
    let probe = std::env::args().any(|arg| arg == "--local-qwen-diagnostics");
    let dialogs = std::env::args().any(|arg| arg == "--local-qwen-dialogs");
    let local_qwen = read
        || approval
        || ordinary
        || probe
        || dialogs
        || std::env::args().any(|arg| arg == "--local-qwen");
    let pinyin = std::env::args().any(|arg| arg == "--system-pinyin");
    assert!(
        !pinyin || cfg!(target_os = "macos"),
        "System Pinyin requires macOS"
    );
    assert!(!(local_qwen || pinyin) || std::env::var_os("CI").is_none());
    assert!(cfg!(debug_assertions) || !(local_qwen || pinyin));
    assert!(
        std::env::args()
            .filter(|a| a.starts_with("--local-qwen") || a == "--system-pinyin")
            .count()
            <= 1,
        "Run one explicit verification mode at a time"
    );
    let data = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../target")
        .canonicalize()
        .unwrap()
        .join(format!("xiuer-webview-{}", std::process::id()));
    fs::create_dir(&data).unwrap();
    let project = std::env::temp_dir().join(format!("xiuer-read-{}", std::process::id()));
    let mut runtime = DesktopRuntime::open(&data, &data).unwrap();
    let mut marker = None;
    if !cfg!(debug_assertions) {
        // Seed the index as an earlier build would. Never enable mock sends in Release.
        fs::create_dir(&project).unwrap();
        let workspace = runtime.index.remember("demo", &project, "旧项目").unwrap();
        let id = format!("{:032x}", std::process::id());
        runtime
            .index
            .create(&id, &workspace, &id, "mock", "sdk-fixture")
            .unwrap();
        // The initial in-memory session list stays empty until the restart below.
    }
    if read || ordinary {
        // Only the renderer and SDK call path are exercised here. Bypass the interactive
        // picker with a new, isolated project and the same Rust grant checks.
        fs::create_dir(&project).unwrap();
        let mut bytes = [0; 4];
        getrandom::fill(&mut bytes).unwrap();
        let code = format!("XI{:08X}", u32::from_be_bytes(bytes));
        if ordinary {
            fs::write(project.join("README.md"), "\u{feff}## 启动\r\nnpm start").unwrap();
        } else {
            fs::write(project.join("answer.txt"), format!("CHECK_CODE={code}\n")).unwrap();
        }
        fs::write(project.join(".env"), "SYNTHETIC_DENIED=unavailable").unwrap();
        let (root, identity) = xiuer_harness::selection(&project, &data).unwrap();
        let workspace = runtime
            .index
            .remember(
                "test-project",
                &root,
                if ordinary {
                    "写入验收"
                } else {
                    "只读验收"
                },
            )
            .unwrap();
        runtime.index.authorize(&workspace, &identity).unwrap();
        runtime
            .sessions
            .open_model(&workspace, root, xiuer_harness::provider::QWEN)
            .unwrap();
        drop(runtime);
        runtime = DesktopRuntime::open(&data, &data).unwrap();
        if read {
            marker = Some(code);
        }
    }
    let reopen = data.clone();
    let app = builder()
        .manage(Mutex::new(Some(runtime)))
        .setup(move |app| {
            let window = app.get_webview_window("main").unwrap();
            let handle = app.handle().clone();
            thread::spawn(move || {
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    smoke(
                        window,
                        &reopen,
                        local_qwen,
                        marker.as_deref(),
                        approval,
                        ordinary,
                    )
                }));
                // Release this test's runtime before exiting the event loop. Do not
                // reopen its data directory while a WebView can still own the lock.
                let state = handle.state::<Mutex<Option<DesktopRuntime>>>();
                let host = state.lock().unwrap_or_else(|e| e.into_inner()).take();
                if let Some(host) = &host {
                    for p in host
                        .index
                        .workspaces()
                        .unwrap_or_default()
                        .into_iter()
                        .filter(|p| p.practice)
                    {
                        if host
                            .index
                            .can_propose(&p.id, &p.identity, &p.root)
                            .unwrap_or(false)
                        {
                            let _ = fs::remove_file(p.root.join("README.md"));
                            let _ = fs::remove_dir(p.root);
                        }
                    }
                }
                drop(host);
                handle.exit(i32::from(result.is_err()));
            });
            Ok(())
        })
        .build(tauri::generate_context!())
        .unwrap();
    let status = app.run_return(handle_event);
    remove_fixture(&data).unwrap();
    if read || ordinary || !cfg!(debug_assertions) {
        remove_fixture(&project).unwrap();
    }
    assert_eq!(status, 0);
    if !cfg!(debug_assertions) {
        println!("PASS  Release restored demo, local diagnostics, proxy override and reset.");
        return;
    }
    if dialogs {
        println!("PASS  Local Qwen native history and file review dialogs.");
        return;
    }
    if ordinary {
        println!(
            "PASS  Local Qwen, explicit confirm on an authorized non-practice test folder, BOM, CRLF, no final newline, disk and restart."
        );
        return;
    }
    if approval {
        println!(
            "PASS  Local Qwen practice, exact preview, one approval, disk verification and restart."
        );
        return;
    }
    if read {
        println!(
            "PASS  Workbench, local Qwen list and read, random marker, tool cards and restart."
        );
        return;
    }
    if probe {
        println!(
            "PASS  Local Qwen diagnostics, isolated probe, no history or proxy connection, clean restart."
        );
        return;
    }
    if local_qwen {
        println!(
            "PASS  Local Ollama Qwen, explicit online proxy unused, verified handshake and stream, no retained proxy on restart."
        );
        return;
    }
    println!(
        "PASS  Native workbench, real IPC and adapter, refresh, cancellation, Pi SDK, model switch, consent gate and offline history recovery."
    );
}

// Windows can still report a sharing violation just after the WebView exits.
// Retry only teardown of our own fixture. Persistent locks must fail the test.
fn remove_fixture(path: &std::path::Path) -> std::io::Result<()> {
    use std::time::{Duration, Instant};
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        match std::fs::remove_dir_all(path) {
            Err(error)
                if cfg!(windows)
                    && error.raw_os_error() == Some(32)
                    && Instant::now() < deadline =>
            {
                std::thread::sleep(Duration::from_millis(50))
            }
            result => return result,
        }
    }
}

fn smoke(
    window: tauri::WebviewWindow,
    data: &std::path::Path,
    local_qwen: bool,
    marker: Option<&str>,
    approval: bool,
    ordinary: bool,
) {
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
                start.elapsed() < Duration::from_secs(if local_qwen { 150 } else { 20 }),
                "waiting for {query}"
            );
            thread::sleep(Duration::from_millis(35));
        }
    };
    #[cfg(debug_assertions)]
    if std::env::args().any(|arg| arg == "--local-qwen-dialogs") {
        wait("document.querySelector('.start-actions') && window.__TAURI_INTERNALS__");
        native::dialogs(&window, data, true, wait);
        return;
    }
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
    let restart = || {
        let state = window.state::<std::sync::Mutex<Option<DesktopRuntime>>>();
        {
            let mut host = state.lock().unwrap();
            drop(host.take());
            *host = Some(DesktopRuntime::open(data, data).unwrap());
        }
        window
            .eval("document.body.dataset.beforeRestart = 'yes'; location.reload()")
            .unwrap();
    };
    let send = ".send[aria-label=\"发送\"]";
    let stop = ".send[aria-label=\"停止模拟\"]";
    let qwen_selected = format!(
        "document.querySelector('.toolbar button.mode')?.textContent.includes({})",
        serde_json::to_string(xiuer_harness::provider::QWEN.model).unwrap()
    );
    let practice = || {
        if !ordinary {
            click(".practice-project");
        }
        wait(
            "document.querySelector('.access-mode')?.textContent.includes('只读') && !document.querySelector('.user')",
        );
        if approval {
            click(".toolbar button.mode");
            click("[data-provider=\"ollama\"]");
            wait("document.querySelector('.ollama-note')?.textContent.includes('127.0.0.1:11434')");
            click("dialog [aria-label=\"关闭\"]");
            wait(&qwen_selected);
        }
        click(".access-mode");
        wait("document.querySelector('.access-mode')?.textContent.includes('逐次确认')");
        if ordinary {
            wait(&qwen_selected);
            type_text(
                "请先使用 workspace_read 读取 README.md，再调用 workspace_patch，把唯一一处 npm start 改成 npm run dev。oldText 只填 npm start，newText 只填 npm run dev。只提议这一次，等待工具返回后简短说明结果。",
            );
        } else {
            click(".suggestions button");
        }
        wait(if approval || ordinary {
            "document.querySelector('textarea')?.value === '请先使用 workspace_read 读取 README.md，再调用 workspace_patch，把唯一一处 npm start 改成 npm run dev。oldText 只填 npm start，newText 只填 npm run dev。只提议这一次，等待工具返回后简短说明结果。'"
        } else {
            "document.querySelector('textarea')?.value === '把 README.md 中的 npm start 改成 npm run dev。'"
        });
        let started = Instant::now();
        click(send);
        wait(
            "document.querySelector('.approval .diff-row.remove') || document.querySelector('.outcome')",
        );
        let state = window.state::<std::sync::Mutex<Option<DesktopRuntime>>>();
        let (id, file) = {
            let host = state.lock().unwrap();
            let host = host.as_ref().unwrap();
            let id = host.sessions.active().unwrap();
            let view = host.sessions.snapshot(&id).unwrap();
            let project = host
                .index
                .workspaces()
                .unwrap()
                .into_iter()
                .find(|p| {
                    p.practice != ordinary
                        && p.id == view.workspace_id
                        && (!ordinary || p.id == "test-project")
                })
                .unwrap();
            assert!(
                host.index
                    .can_propose(&project.id, &project.identity, &project.root)
                    .unwrap()
            );
            assert_eq!(
                view.selection.provider,
                if approval || ordinary {
                    "ollama"
                } else {
                    "mock"
                }
            );
            let diff = &view.pending_approval.as_ref().unwrap().diff;
            assert_eq!(view.pending_approval.as_ref().unwrap().path, "README.md");
            assert_eq!(diff.removed, ["npm start"]);
            assert_eq!(diff.added, ["npm run dev"]);
            assert_eq!(diff.context_before, ["## 启动"]);
            (id, project.root.join("README.md"))
        };
        assert_eq!(
            std::fs::read_to_string(&file).unwrap(),
            if ordinary {
                "\u{feff}## 启动\r\nnpm start"
            } else {
                "## 启动\nnpm start\n"
            }
        );
        wait(
            r#"document.querySelector('.approval .remove code')?.textContent === 'npm start' && document.querySelector('.approval .add code')?.textContent === 'npm run dev' && document.activeElement !== document.querySelector('[data-decision="approve"]')"#,
        );
        if !approval {
            window
                .eval("document.body.dataset.beforeRestart = 'yes'; location.reload()")
                .unwrap();
            wait(
                "!document.body?.dataset.beforeRestart && document.querySelector('.approval .diff-row.add')",
            );
        }
        click("[data-decision=\"approve\"]");
        wait(
            "!document.querySelector('.progress') && !document.querySelector('.approval') && document.querySelector('.file-verified')",
        );
        assert_eq!(
            std::fs::read_to_string(&file).unwrap(),
            if ordinary {
                "\u{feff}## 启动\r\nnpm run dev"
            } else {
                "## 启动\nnpm run dev\n"
            }
        );
        let check = || {
            let host = state.lock().unwrap();
            let view = host.as_ref().unwrap().sessions.snapshot(&id).unwrap();
            assert_eq!(view.run.unwrap().state, "completed");
            assert_eq!(view.file_outcome.as_deref(), Some("verified"));
            assert!(view.pending_approval.is_none());
            assert_eq!(
                view.tools
                    .iter()
                    .filter(
                        |t| t.name == "workspace_patch" && t.result_code.as_deref() == Some("OK")
                    )
                    .count(),
                1
            );
            assert!(
                view.tools
                    .iter()
                    .any(|t| t.name == "workspace_read" && t.path.as_deref() == Some("README.md"))
            );
        };
        check();
        println!(
            "Practice verified in {:.2}s",
            started.elapsed().as_secs_f64()
        );
        restart();
        wait(
            "!document.body?.dataset.beforeRestart && document.querySelector('.access-mode')?.textContent.includes('只读') && document.querySelector('.file-verified') && !document.querySelector('.approval')",
        );
        check();
        assert_eq!(
            std::fs::read_to_string(&file).unwrap(),
            if ordinary {
                "\u{feff}## 启动\r\nnpm run dev"
            } else {
                "## 启动\nnpm run dev\n"
            }
        );
    };
    if approval || ordinary {
        practice();
        return;
    }
    if let Some(code) = marker {
        wait(&format!(
            "{qwen_selected} && !document.querySelector('.user')"
        ));
        type_text(
            "先调用 workspace_list，path 为 . ，列出根目录。然后调用 workspace_read，读取清单里唯一的 txt 文件。只输出文件中 CHECK_CODE 等号右边的值，不要猜测。",
        );
        let started = Instant::now();
        click(send);
        wait("document.querySelector('.progress') || document.querySelector('.outcome')");
        wait(
            "!document.querySelector('.progress') && (document.querySelector('.assistant p') || document.querySelector('.outcome'))",
        );
        let check = || {
            let state = window.state::<std::sync::Mutex<Option<DesktopRuntime>>>();
            let host = state.lock().unwrap();
            let book = &host.as_ref().unwrap().sessions;
            let view = book.snapshot(&book.list()[0]).unwrap();
            assert_eq!(view.selection, xiuer_harness::provider::QWEN);
            assert_eq!(
                view.run.as_ref().unwrap().state,
                "completed",
                "{:?}",
                view.run.as_ref().unwrap().reason
            );
            let tools = &view.tools;
            assert!(tools.iter().any(|t| t.name == "workspace_list"
                && t.path.as_deref() == Some(".")
                && t.entry_count == Some(1)));
            assert!(tools.iter().any(|t| t.name == "workspace_read"
                && t.path.as_deref() == Some("answer.txt")
                && t.result_code.as_deref() == Some("OK")));
            assert!(
                view.messages
                    .iter()
                    .any(|m| m.role == "assistant" && m.text.contains(code)),
                "missing expected marker"
            );
            assert_eq!(view.messages.iter().filter(|m| m.role == "user").count(), 1);
            assert!(
                view.messages
                    .iter()
                    .all(|m| !m.text.contains("SYNTHETIC_DENIED"))
            );
            tools.clone()
        };
        let before = check();
        let cards = r#"document.querySelector('[data-tool="workspace_list"][data-status="completed"]') && document.querySelector('[data-tool="workspace_read"][data-status="completed"]')?.textContent.includes("answer.txt")"#;
        wait(cards);
        println!(
            "Local tool completion in {:.2}s, {} receipts",
            started.elapsed().as_secs_f64(),
            before.len()
        );
        restart();
        wait(
            "!document.body?.dataset.beforeRestart && document.querySelector('.assistant p') && !document.querySelector('.progress')",
        );
        wait(cards);
        assert_eq!(before, check());
        return;
    }
    let archived = !cfg!(any(debug_assertions, feature = "acceptance"));
    wait("document.querySelector('.start h1')?.textContent === '打开一个项目'");
    wait("document.querySelector('.local')?.textContent === '未选择模型'");
    wait("document.querySelector('footer')?.textContent.includes('打开项目后')");
    if cfg!(debug_assertions) {
        click(".start-actions button:last-child");
    } else {
        restart();
        if archived {
            wait(
                "document.querySelector('.resume')?.textContent.includes('仅供查看') && !document.querySelector('textarea')",
            );
        }
    }
    // A closed proxy would fail the run. A listening one also detects any attempted use.
    let trap = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    trap.set_nonblocking(true).unwrap();
    let network = || {
        click(if archived {
            ".resume"
        } else {
            ".toolbar button.mode"
        });
        click("[data-tab=\"network\"]");
        wait("document.querySelector('.network-status')?.textContent.includes('运行中')");
    };
    let apply_proxy = |address: &str| {
        window.eval(format!(r#"(() => {{
            const field = document.querySelector('.proxy-settings input');
            Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(field, {});
            field.dispatchEvent(new Event('input', {{bubbles:true}}));
        }})()"#,serde_json::to_string(address).unwrap())).unwrap();
        click(".apply-proxy");
        wait("document.querySelector('.proxy-settings input')?.value === ''");
    };
    network();
    wait("document.querySelector('[data-source=\"direct\"]')");
    if !cfg!(debug_assertions) {
        // Simulate a manual system route without changing the machine's settings.
        let state = window.state::<std::sync::Mutex<Option<DesktopRuntime>>>();
        let sessions = state.lock().unwrap().as_ref().unwrap().sessions.clone();
        let address = trap.local_addr().unwrap().to_string();
        sessions.with_system_proxy(move || xiuer_harness::network::Route::manual(&address, ""));
        click(".network-settings header button");
        wait(
            "document.querySelector('[data-source=system]') && !document.querySelector('.run-check')",
        );
        apply_proxy(&trap.local_addr().unwrap().to_string());
        wait(
            "document.querySelector('[data-source=application]') && !document.querySelector('.network-settings [role=alert]')",
        );
        click("dialog [aria-label=\"关闭\"]");
        network();
        wait("document.querySelector('[data-source=application]')");
        click(".reset-proxy");
        wait(
            "document.querySelector('[data-source=system]') && !document.querySelector('.reset-proxy') && !document.querySelector('.network-settings [role=alert]')",
        );
        assert_eq!(
            trap.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
        return;
    }
    apply_proxy("user:private@host.invalid:8000");
    wait(
        "document.querySelector('.network-settings [role=alert]')?.textContent.includes('认证') && !document.querySelector('.network-settings').textContent.includes('private')",
    );
    apply_proxy(&trap.local_addr().unwrap().to_string());
    wait("document.querySelector('[data-source=\"application\"]')");
    click("dialog [aria-label=\"关闭\"]");
    if local_qwen {
        click(".toolbar button.mode");
        click("[data-provider=\"ollama\"]");
        wait("document.querySelector('.ollama-note')?.textContent.includes('127.0.0.1:11434')");
        click("dialog [aria-label=\"关闭\"]");
        wait(&format!(
            "{qwen_selected} && !document.querySelector('.user')"
        ));
        if std::env::args().any(|arg| arg == "--local-qwen-diagnostics") {
            type_text("SYNTHETIC_DRAFT");
            network();
            let started = Instant::now();
            click(".run-check");
            wait(
                "document.querySelector('.network-settings')?.textContent.includes('最近一次连接测试') && document.querySelector('.run-check')",
            );
            wait(
                "document.querySelector('[data-success=true]') && document.querySelector('[data-source=application]') && document.querySelector('.network-status')?.textContent.includes('本机回环') && document.querySelector('.network-status')?.textContent.includes('已握手')",
            );
            assert_eq!(
                trap.accept().unwrap_err().kind(),
                std::io::ErrorKind::WouldBlock
            );
            click("dialog [aria-label=\"关闭\"]");
            wait(
                "!document.querySelector('article') && document.querySelector('textarea')?.value === 'SYNTHETIC_DRAFT'",
            );
            {
                let state = window.state::<std::sync::Mutex<Option<DesktopRuntime>>>();
                let guard = state.lock().unwrap();
                let host = guard.as_ref().unwrap();
                for id in host.sessions.list() {
                    let view = host.sessions.snapshot(&id).unwrap();
                    assert!(
                        view.run.is_none() && view.messages.is_empty() && view.tools.is_empty()
                    );
                    assert!(!host.index.tree(&id).unwrap().exists());
                }
            }
            println!(
                "Local connection check in {:.2}s",
                started.elapsed().as_secs_f64()
            );
            restart();
            wait(&format!(
                "!document.body?.dataset.beforeRestart && {qwen_selected}"
            ));
            network();
            wait(
                "document.querySelector('[data-source=direct]') && document.querySelector('.network-status')?.textContent.includes('尚未测试')",
            );
            return;
        }
        click(".suggestions button");
        wait("document.querySelector('textarea')?.value === '请只回复「连接成功」。'");
        let started = Instant::now();
        click(send);
        wait("document.querySelector('.progress') || document.querySelector('.outcome')");
        wait(
            "!document.querySelector('.progress') && (document.querySelector('.assistant p') || document.querySelector('.outcome'))",
        );
        let state = window.state::<std::sync::Mutex<Option<DesktopRuntime>>>();
        {
            let host = state.lock().unwrap();
            let book = &host.as_ref().unwrap().sessions;
            let view = book
                .list()
                .iter()
                .map(|id| book.snapshot(id).unwrap())
                .find(|s| s.selection.provider == "ollama")
                .unwrap();
            assert_eq!(
                view.run.as_ref().unwrap().state,
                "completed",
                "{:?}",
                view.run.as_ref().unwrap().reason
            );
            assert_eq!(view.messages.len(), 2);
            assert!(
                view.messages[1].text.trim() == "连接成功",
                "Unexpected local answer, {} characters",
                view.messages[1].text.chars().count()
            );
        }
        network();
        wait(
            "document.querySelector('.network-status')?.textContent.includes('本机回环') && document.querySelector('.network-status')?.textContent.includes('已握手') && document.querySelector('.network-status')?.textContent.includes('无需密钥') && document.querySelector('[data-success=true]') && document.querySelector('[data-source=application]')",
        );
        assert_eq!(
            trap.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
        click("dialog [aria-label=\"关闭\"]");
        println!(
            "Local completion in {:.2}s",
            started.elapsed().as_secs_f64()
        );
        restart();
        wait(&format!(
            "!document.body?.dataset.beforeRestart && {qwen_selected} && document.querySelectorAll('.user').length === 1 && document.querySelectorAll('.assistant').length === 1 && document.querySelector('.assistant p')?.textContent.trim() === '连接成功' && !document.querySelector('.progress')",
        ));
        network();
        wait(
            "document.querySelector('[data-source=direct]') && document.querySelector('.network-status')?.textContent.includes('尚未测试')",
        );
        click("dialog [aria-label=\"关闭\"]");
        return;
    }
    network();
    click(".reset-proxy");
    wait("document.querySelector('[data-source=direct]')");
    assert_eq!(
        trap.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
    click("dialog [aria-label=\"关闭\"]");
    #[cfg(all(debug_assertions, target_os = "macos"))]
    if std::env::args().any(|arg| arg == "--system-pinyin") {
        native::pinyin(&window, wait);
    }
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
    wait("document.querySelector('[data-provider=\"ollama\"]')?.textContent.includes('无需密钥')");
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

    restart();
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
    click("[aria-label=\"关闭详情\"]");
    click(".session[title=\"/retry\"]");
    wait("document.querySelector('.user p')?.textContent === '/retry'");
    type_text("/untrusted-message");
    click(send);
    wait(
        "!document.querySelector('.progress') && document.querySelector('.assistant:last-of-type p')?.textContent.includes('file:///example.md')",
    );
    wait(
        "!document.querySelector('.assistant p :is(a,button,img,script,iframe,form)') && !window.hijacked",
    );
    click(".assistant:last-of-type p");
    wait(
        "!window.hijacked && !document.querySelector('dialog') && !document.querySelector('.approval')",
    );
    network();
    wait(
        "document.querySelector('.network-status')?.textContent.includes('模拟完成') && !document.querySelector('.network-settings').textContent.includes('example.md')",
    );
    click("dialog [aria-label=\"关闭\"]");
    practice();
    #[cfg(debug_assertions)]
    native::dialogs(&window, data, false, wait);
}
