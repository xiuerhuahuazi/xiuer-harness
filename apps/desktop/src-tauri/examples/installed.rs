//! Separate Release runner. No test switches, test credentials or timing scripts in the product.
use std::{
    env, fs,
    path::Path,
    sync::{Mutex, atomic::Ordering, mpsc},
    thread,
    time::{Duration, Instant},
};
use tauri::Manager;
use xiuer_desktop::{DesktopRuntime, builder, handle_event};
use xiuer_harness::{
    Event, Outcome,
    acceptance::{CHILDREN, FIRST_DELTA},
    provider,
};

fn main() {
    if cfg!(debug_assertions) {
        eprintln!("Use --release");
        std::process::exit(2);
    }
    let args: Vec<_> = env::args().collect();
    let (mode, resources, data) = (&*args[1], Path::new(&args[2]), Path::new(&args[3]));
    assert!(resources.is_absolute() && data.is_absolute());
    if mode == "--local-qwen" {
        assert!(env::var_os("CI").is_none());
    }
    if mode == "migration-error" {
        assert!(DesktopRuntime::open(data, resources).is_err());
        assert!(data.join("history/pre-v2.sqlite3").is_file());
        return;
    }
    if mode != "resume" {
        fs::create_dir(data).unwrap();
    }
    let host = DesktopRuntime::open(data, resources).unwrap();
    match mode {
        "missing" => assert!(matches!(
            host.harness.start("fixture"),
            Err(xiuer_harness::Fault::Unavailable)
        )),
        "sample" => measure(host, args[4].parse().unwrap()),
        "stress" => stress(host, data),
        "seed" | "--local-qwen" => history(host, data, resources, mode == "--local-qwen"),
        "resume" => verify(&host, false),
        _ => panic!("Unknown test"),
    }
    // Pipe only decrements the count after wait() succeeds.
    assert_eq!(CHILDREN.load(Ordering::SeqCst), 0);
}

fn history(host: DesktopRuntime, data: &Path, resources: &Path, qwen: bool) {
    let project = data
        .parent()
        .unwrap()
        .join(if qwen { "Qwen 测试" } else { "测试 项目" });
    fs::create_dir(&project).unwrap();
    fs::write(project.join("README.md"), "synthetic").unwrap();
    let id = host
        .index
        .remember("project", &project, "测试项目")
        .unwrap();
    let model = if qwen {
        provider::QWEN
    } else {
        provider::Model::resolve("mock", "sdk-fixture").unwrap()
    };
    let session = host.sessions.open_model(&id, project, model).unwrap();
    let prompt = if qwen {
        "请只回复「连接成功」。"
    } else {
        "升级前的会话"
    };
    let start = Instant::now();
    host.sessions
        .start(&host.harness, &session.session_id, "history", prompt)
        .unwrap();
    wait_until(120, || host.sessions.active().is_none());
    if qwen {
        println!("Local Qwen completion {} ms", start.elapsed().as_millis());
    }
    verify(&host, qwen);
    drop(host);
    verify(&DesktopRuntime::open(data, resources).unwrap(), qwen);
}

fn verify(host: &DesktopRuntime, qwen: bool) {
    let ids = host.sessions.list();
    assert_eq!(ids.len(), 1);
    let view = host.sessions.read(&host.harness, &ids[0]).unwrap();
    assert_eq!(view.run.unwrap().state, "completed");
    assert!(!view.history_error && view.tools.is_empty());
    assert_eq!(view.messages.len(), 2);
    let expected = if qwen {
        "连接成功"
    } else {
        "这是 Pi SDK 离线模拟回复。"
    };
    assert!(view.messages[1].text.trim() == expected);
}

fn wait_until(seconds: u64, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(seconds);
    while !done() {
        assert!(Instant::now() < deadline, "Timeout after {seconds}s");
        thread::sleep(Duration::from_millis(3));
    }
}

fn stress(host: DesktopRuntime, data: &Path) {
    let run = host.harness.start("/burst").unwrap();
    let next = || run.events.recv_timeout(Duration::from_secs(15)).unwrap();
    assert_eq!(next(), Event::Started);
    let mut text = String::new();
    for _ in 0..10_000 {
        let Event::Delta { text: piece, .. } = next() else {
            panic!("Missing delta")
        };
        text.push_str(&piece);
    }
    assert_eq!(text, "字".repeat(10_000));
    assert!(matches!(next(), Event::Final {text: complete, ..} if complete == text));
    assert_eq!(next(), Event::Finished(Outcome::Completed));

    let project = data.parent().unwrap().join("测试 项目");
    let id = host.index.remember("w", &project, "合成项目").unwrap();
    let sessions = &host.sessions;
    let session = sessions
        .open_model(&id, project, provider::MOCK)
        .unwrap()
        .session_id;
    let mut worst = 0;
    for i in 0..20 {
        let run = sessions
            .start(&host.harness, &session, &i.to_string(), "/wait")
            .unwrap();
        wait_until(15, || {
            sessions.snapshot(&session).unwrap().run.unwrap().state == "running"
        });
        let start = Instant::now();
        sessions
            .cancel(&host.harness, &session, &run.run_id)
            .unwrap();
        wait_until(5, || sessions.active().is_none());
        worst = worst.max(start.elapsed().as_millis());
        let snapshot = sessions.snapshot(&session).unwrap();
        assert_eq!(snapshot.run.unwrap().state, "cancelled");
        assert!(snapshot.pending_approval.is_none());
    }
    assert!(worst <= 5000);
    drop(host);
    assert_eq!(CHILDREN.load(Ordering::SeqCst), 0);
    println!(
        "PASS  A25 10000 deltas, 20 cancels, max {worst} ms, no pending approval or unreaped child"
    );
}

fn sample(window: &tauri::WebviewWindow, query: &str) -> Vec<f64> {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let (tx, rx) = mpsc::channel();
        window
            .eval_with_callback(query, move |value| {
                let _ = tx.send(value);
            })
            .unwrap();
        if let Ok(value) = rx.recv_timeout(Duration::from_millis(100))
            && let Ok(sample) = serde_json::from_str(&value)
        {
            return sample;
        }
        assert!(Instant::now() < deadline, "Waiting for {query}");
        thread::sleep(Duration::from_millis(3));
    }
}

fn collect(window: tauri::WebviewWindow, launch_ms: u64) {
    let cold = sample(&window, "window.readyAt ? [window.readyAt] : null")[0] - launch_ms as f64;
    sample(&window, "window.firstVisible ? [1] : null");
    let first = FIRST_DELTA.get().unwrap().elapsed().as_secs_f64() * 1000.;
    let times = sample(&window, "window.stopTimes || null");
    assert!(cold > 0. && times[1] <= 5000.);
    println!(
        "{}",
        serde_json::json!({"cold":cold, "first":first, "stop":times[0], "settled":times[1]})
    );
}

fn measure(host: DesktopRuntime, launch_ms: u64) {
    let plugin = tauri::plugin::Builder::<tauri::Wry>::new("measure")
        .js_init_script(include_str!("measure.js"))
        .build();
    let app = builder()
        .manage(Mutex::new(Some(host)))
        .plugin(plugin)
        .setup(move |app| {
            let window = app.get_webview_window("main").unwrap();
            let handle = app.handle().clone();
            thread::spawn(move || {
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    collect(window, launch_ms)
                }));
                handle.exit(i32::from(result.is_err()));
            });
            Ok(())
        })
        .build(tauri::generate_context!())
        .unwrap();
    assert_eq!(app.run_return(handle_event), 0);
}
