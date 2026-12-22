use std::{
    ffi::{CString, c_char, c_void},
    fs,
    path::Path,
    sync::Mutex,
    thread,
    time::{Duration, Instant},
};
use tauri::{Manager, WebviewWindow};
use xiuer_desktop::DesktopRuntime;
use xiuer_harness::{
    provider::{Model, QWEN},
    sessions::{Sessions, Snapshot},
};

#[link(name = "xiuer_acceptance", kind = "static")]
unsafe extern "C" {
    fn xiuer_test_dialog(
        parent: *mut c_void,
        confirm: i32,
        expected: *const c_char,
        folder: *const c_char,
    ) -> i32;
    #[cfg(target_os = "macos")]
    fn xiuer_test_pinyin(parent: *mut c_void, enter: i32) -> i32;
}

#[cfg(target_os = "macos")]
pub fn pinyin(window: &WebviewWindow, wait: impl Fn(&str)) {
    assert!(std::env::var_os("CI").is_none());
    window.set_focus().unwrap();
    let parent = window.ns_window().unwrap();
    for enter in [false, true] {
        window.eval(r#"(() => {
            const field = document.querySelector("textarea");
            field.focus();
            field.select();
            window.ime = { start: 0, end: 0 };
            field.addEventListener('compositionstart', e => { if (e.isTrusted) window.ime.start++; }, {once:true});
            field.addEventListener('compositionend', e => { if (e.isTrusted) window.ime.end++; }, {once:true});
        })()"#).unwrap();
        wait(
            "document.activeElement === document.querySelector('textarea') && window.ime?.start === 0",
        );
        // SAFETY: our test window lives until the worker returns. AppKit access
        // is confined to the main queue and the original input source restored.
        assert_eq!(unsafe { xiuer_test_pinyin(parent, i32::from(enter)) }, 0);
        wait(
            "window.ime.start === 1 && window.ime.end === 1 && !document.querySelector('.user,.progress')",
        );
        if enter {
            wait("['ceshi','测试'].includes(document.querySelector('textarea').value.trim())");
        } else {
            wait("document.querySelector('textarea').value === '测试'");
        }
    }
    println!(
        "PASS  A03 system Pinyin, native composition and candidate commit, no submission, input source restored."
    );
}

fn until(book: &Sessions, id: &str, state: &str) -> Snapshot {
    let deadline = Instant::now() + Duration::from_secs(150);
    loop {
        let view = book.snapshot(id).unwrap();
        if view.run.as_ref().is_some_and(|r| r.state == state) {
            return view;
        }
        assert!(
            Instant::now() < deadline && view.run.as_ref().is_some_and(|r| r.active()),
            "expected {state}"
        );
        thread::sleep(Duration::from_millis(30));
    }
}

fn decide(
    window: &WebviewWindow,
    wait: &impl Fn(&str),
    expected: &str,
    root: Option<&str>,
    confirm: bool,
) {
    #[cfg(windows)]
    let parent = window.hwnd().unwrap().0;
    #[cfg(target_os = "macos")]
    let parent = window.ns_window().unwrap();
    let text = CString::new(expected).unwrap();
    let folder = root.map(|r| CString::new(r.trim_start_matches(r"\\?\")).unwrap());
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        thread::sleep(Duration::from_millis(100));
        // SAFETY: the window and both strings outlive the call. The native
        // probes reject other owners and don't retain the borrowed pointers.
        let result = unsafe {
            xiuer_test_dialog(
                parent,
                i32::from(confirm),
                text.as_ptr(),
                folder.as_ref().map_or(std::ptr::null(), |s| s.as_ptr()),
            )
        };
        assert!(result >= 0, "native dialog probe failed with code {result}");
        if result == 1 {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "expected native dialog with fixture details, last probe stage {result}"
        );
    }
    wait("window.fixtureDecision === 'matched'");
}

pub fn dialogs(window: &WebviewWindow, data: &Path, local: bool, wait: impl Fn(&str)) {
    let state = window.state::<Mutex<Option<DesktopRuntime>>>();
    let model = if local {
        assert!(std::env::var_os("CI").is_none());
        QWEN
    } else {
        Model::resolve("mock", "sdk-fixture").unwrap()
    };
    let start = Instant::now();
    let fixture = state
        .lock()
        .unwrap()
        .as_ref()
        .unwrap()
        .index
        .practice("native-dialogs")
        .unwrap();
    let file = fixture.root.join("README.md");
    let original = fs::read(&file).unwrap();
    let open = |confirm: bool, prompt: &str| {
        let guard = state.lock().unwrap();
        let host = guard.as_ref().unwrap();
        let id = host
            .sessions
            .open_model(&fixture.id, fixture.root.clone(), model)
            .unwrap()
            .session_id;
        if confirm {
            host.sessions
                .configure(&host.harness, &id, "confirm", model.model)
                .unwrap();
        }
        host.sessions
            .start(
                &host.harness,
                &id,
                if confirm {
                    "review-dialog"
                } else {
                    "clear-dialog"
                },
                prompt,
            )
            .unwrap();
        id
    };
    let dispatch = |request: serde_json::Value, key: &str, confirm: bool| {
        window
            .eval(format!(
                r#"window.fixtureDecision = "waiting";
            window.__TAURI_INTERNALS__.invoke("workbench", {{request:{request}}}).then(r => {{
                window.fixtureDecision = r.data?.{key} === {confirm} ? "matched" : "unexpected";
            }});"#
            ))
            .unwrap();
    };

    let title = "请只回复「连接成功」。";
    let id = open(false, title);
    let (tree, count) = {
        let guard = state.lock().unwrap();
        let host = guard.as_ref().unwrap();
        let view = until(&host.sessions, &id, "completed");
        assert_eq!(view.title, title);
        assert!(view.tools.is_empty() && view.messages.len() == 2);
        (host.index.tree(&id).unwrap(), host.sessions.list().len())
    };
    let saved = fs::read(&tree).unwrap();
    for confirm in [false, true] {
        dispatch(
            serde_json::json!({"command":"session.clear","sessionId":id}),
            "cleared",
            confirm,
        );
        decide(window, &wait, title, None, confirm);
        let guard = state.lock().unwrap();
        let host = guard.as_ref().unwrap();
        assert_eq!(host.sessions.list().len(), count - usize::from(confirm));
        if confirm {
            assert!(!tree.exists());
        } else {
            assert_eq!(fs::read(&tree).unwrap(), saved);
        }
        assert_eq!(fs::read(&file).unwrap(), original);
    }
    println!("PASS  A09 native dialog, default cancel and clear only the selected session.");

    // Force a real review without changing the contents or racing a write.
    #[cfg(windows)]
    fs::write(fixture.root.join("README.md:example"), "test").unwrap();
    #[cfg(target_os = "macos")]
    assert!(
        std::process::Command::new("/usr/bin/xattr")
            .args(["-w", "test.xiuer", "test"])
            .arg(&file)
            .status()
            .unwrap()
            .success()
    );
    let review = open(
        true,
        if local {
            "请先使用 workspace_read 读取 README.md，再调用 workspace_patch，把唯一一处 npm start 改成 npm run dev。oldText 只填 npm start，newText 只填 npm run dev。只提议这一次，等待工具返回后简短说明结果。"
        } else {
            "把 README.md 中的 npm start 改成 npm run dev。"
        },
    );
    {
        let mut guard = state.lock().unwrap();
        let host = guard.as_ref().unwrap();
        let proposal = until(&host.sessions, &review, "awaiting_approval")
            .pending_approval
            .unwrap();
        // Never log arbitrary model output, including on a mismatched diff.
        assert!(
            proposal.path == "README.md"
                && proposal.diff.removed == ["npm start"]
                && proposal.diff.added == ["npm run dev"],
            "unexpected fixture proposal"
        );
        assert!(
            host.harness
                .decide_approval("main", &proposal.approval_id, true)
        );
        let result = until(&host.sessions, &review, "completed");
        assert_eq!(result.file_outcome.as_deref(), Some("needs_review"));
        assert_eq!(fs::read(&file).unwrap(), original);
        drop(guard.take());
    }
    assert!(
        std::process::Command::new(env!("XIUER_DEV_NODE"))
            .env_remove("NODE_OPTIONS")
            .args([
                "-e",
                "require('node:fs').writeFileSync(process.argv[1], 'external')"
            ])
            .arg(&file)
            .status()
            .unwrap()
            .success()
    );
    let ticket = {
        let mut guard = state.lock().unwrap();
        *guard = Some(DesktopRuntime::open(data, data).unwrap());
        let host = guard.as_ref().unwrap();
        assert!(host.sessions.prepare_clear(&review).is_err());
        let mut reviews = host.index.reviews().unwrap();
        assert_eq!(reviews.len(), 1);
        let ticket = reviews.pop().unwrap();
        assert!(ticket.session_id == review && ticket.path.as_deref() == Some("README.md"));
        ticket
    };
    for confirm in [false, true] {
        dispatch(
            serde_json::json!({"command":"recovery.acknowledge","operationId":ticket.operation_id}),
            "acknowledged",
            confirm,
        );
        decide(
            window,
            &wait,
            &ticket.operation_id,
            Some(&ticket.root),
            confirm,
        );
        let guard = state.lock().unwrap();
        let host = guard.as_ref().unwrap();
        assert_eq!(host.index.reviews().unwrap().is_empty(), confirm);
        assert_eq!(host.sessions.prepare_clear(&review).is_ok(), confirm);
        assert_eq!(fs::read(&file).unwrap(), b"external");
    }
    let mut guard = state.lock().unwrap();
    drop(guard.take());
    *guard = Some(DesktopRuntime::open(data, data).unwrap());
    let host = guard.as_ref().unwrap();
    let archived = host.sessions.read(&host.harness, &review).unwrap();
    assert_eq!(archived.file_outcome.as_deref(), Some("acknowledged"));
    assert!(
        archived
            .tools
            .iter()
            .any(|t| t.operation_id.as_deref() == Some(&ticket.operation_id))
    );
    assert!(!tree.exists() && host.sessions.snapshot(&id).is_err());
    assert_eq!(fs::read(&file).unwrap(), b"external");
    println!(
        "PASS  A20 native dialog, project, file, operation, cancelled review, acknowledgement and restart. A09+A20 elapsed {:.2}s.",
        start.elapsed().as_secs_f64()
    );
}
