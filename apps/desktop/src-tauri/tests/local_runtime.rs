#![cfg(debug_assertions)]

use std::{
    env, fs, io,
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::{AtomicUsize, Ordering},
    time::{Duration, Instant},
};
use xiuer_desktop::DesktopRuntime;
use xiuer_harness::{Event, Fault, Outcome, Run, Runtime};

struct Sandbox(PathBuf);

impl Sandbox {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let path = env::temp_dir().join(format!(
            "xiuer-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn open(&self) -> DesktopRuntime {
        DesktopRuntime::open(&self.0, &self.0).unwrap()
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

fn next(run: &Run) -> Event {
    run.events.recv_timeout(Duration::from_secs(15)).unwrap()
}
fn end(run: &Run) -> Outcome {
    loop {
        if let Event::Finished(outcome) = next(run) {
            assert!(run.events.recv_timeout(Duration::from_secs(1)).is_err());
            return outcome;
        }
    }
}

fn peer(scenario: &str) -> Command {
    let mut cmd = Command::new(env!("XIUER_DEV_NODE"));
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    cmd.current_dir(root)
        .arg(root.join("tests/fault-worker.mjs"))
        .arg(scenario);
    cmd
}

fn faulty(scenario: &'static str) -> Runtime {
    Runtime::new(move || Ok(peer(scenario))).unwrap()
}

#[test]
fn same_data_directory_has_one_owner_across_processes() {
    const KEY: &str = "XIUER_TEST_LOCK_DIR";
    if let Some(path) = env::var_os(KEY) {
        let dir = Path::new(&path);
        assert!(
            matches!(DesktopRuntime::open(dir,dir), Err(e) if e.kind()==io::ErrorKind::WouldBlock)
        );
        return;
    }
    let first = Sandbox::new();
    let second = Sandbox::new();
    let owner = first.open();
    let independent = second.open();
    let a = owner.harness.start("/wait").unwrap();
    let b = independent.harness.start("/wait").unwrap();
    assert_eq!(next(&a), Event::Started);
    assert_eq!(next(&b), Event::Started);
    let child = Command::new(env::current_exe().unwrap())
        .args([
            "--exact",
            "same_data_directory_has_one_owner_across_processes",
        ])
        .env(KEY, &first.0)
        .output()
        .unwrap();
    assert!(child.status.success());
    assert!(String::from_utf8_lossy(&child.stdout).contains("1 passed"));
    drop(owner);
    assert_eq!(end(&a), Outcome::Cancelled);
    let _replacement = first.open();
    assert!(independent.harness.cancel(&b.id));
    assert_eq!(end(&b), Outcome::Cancelled);
}

#[test]
fn real_node_retries_then_streams_exactly_one_final() {
    let sandbox = Sandbox::new();
    let service = sandbox.open();
    let host = &service.harness;
    for text in ["  ", &"大".repeat(10923)] {
        assert!(matches!(host.start(text), Err(Fault::BadRequest)));
    }
    let run = host.start("/retry").unwrap();
    assert_eq!(next(&run), Event::Started);
    let Event::Delta { message_id, text } = next(&run) else {
        panic!("missing first delta")
    };
    assert!(matches!(next(&run), Event::Retrying { attempt: 1, .. }));
    assert!(matches!(host.start("another"), Err(Fault::Busy)));
    let Event::Delta {
        message_id: continued,
        text: second,
    } = next(&run)
    else {
        panic!("missing second delta")
    };
    assert_eq!(continued, message_id);
    assert_eq!(
        next(&run),
        Event::Final {
            message_id,
            text: text + &second
        }
    );
    assert_eq!(next(&run), Event::Finished(Outcome::Completed));
    assert!(run.events.recv_timeout(Duration::from_secs(1)).is_err());
    let followup = host.start("again").unwrap();
    assert_eq!(run.epoch, followup.epoch);
    assert_ne!(run.id, followup.id);
    assert_eq!(end(&followup), Outcome::Completed);
}

fn assert_stream(run: &Run, count: usize) {
    let mut pieces = String::new();
    let mut id = None;
    for index in 0..count {
        let event = next(run);
        let Event::Delta { message_id, text } = event else {
            panic!("expected delta {index}, got {event:?}");
        };
        assert_eq!(id.get_or_insert_with(|| message_id.clone()), &message_id);
        pieces.push_str(&text);
    }
    assert_eq!(
        next(run),
        Event::Final {
            message_id: id.unwrap(),
            text: pieces
        }
    );
    assert_eq!(next(run), Event::Finished(Outcome::Completed));
    assert!(run.events.recv_timeout(Duration::from_secs(1)).is_err());
}

#[test]
fn ten_thousand_deltas_match_the_final_message() {
    let host = faulty("stream");
    let run = host.start("stream").unwrap();
    assert_eq!(next(&run), Event::Started);
    assert_stream(&run, 10000);
}

fn wait_for_backpressure(run: &Run) {
    let start = Instant::now();
    while run.events.len() < run.events.capacity().unwrap() - 2 {
        assert!(start.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn a_full_progress_queue_still_accepts_stop_and_the_receipt() {
    let host = faulty("burst-wait");
    let run = host.start("stream").unwrap();
    wait_for_backpressure(&run);
    assert!(host.cancel(&run.id));
    for event in &run.events {
        if event == Event::Cancelling {
            assert_eq!(next(&run), Event::Finished(Outcome::Cancelled));
            return;
        }
    }
    panic!("missing cancellation");
}

#[test]
fn a_stalled_consumer_receives_one_interruption_and_can_resubmit() {
    let host = faulty("stream");
    let run = host.start("stream").unwrap();
    wait_for_backpressure(&run);
    let start = Instant::now();
    while run.events.len() < run.events.capacity().unwrap() - 1 {
        assert!(start.elapsed() < Duration::from_secs(3));
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(end(&run), Outcome::Interrupted(Fault::SlowConsumer));
    let retry = host.start("retry").unwrap();
    assert_ne!(run.epoch, retry.epoch);
    assert_eq!(next(&retry), Event::Started);
    assert_stream(&retry, 10000);
}

#[test]
fn stopping_before_handshake_discards_the_unsent_request() {
    let host = faulty("silent");
    let run = host.start("pending").unwrap();
    assert!(host.cancel(&run.id));
    assert_eq!(next(&run), Event::Cancelling);
    assert_eq!(next(&run), Event::Finished(Outcome::Cancelled));
}

#[test]
fn closing_an_unresponsive_session_has_a_bounded_wait() {
    let host = faulty("frozen");
    let run = host.start("test").unwrap();
    assert_eq!(next(&run), Event::Started);
    let start = Instant::now();
    drop(host);
    assert_eq!(end(&run), Outcome::Interrupted(Fault::Timeout));
    assert!(start.elapsed() < Duration::from_secs(3));
}

#[test]
fn stop_is_idempotent_and_twenty_rounds_reuse_the_same_worker() {
    let sandbox = Sandbox::new();
    let service = sandbox.open();
    let host = &service.harness;
    let mut epoch = None;
    let mut stale = String::new();
    for _ in 0..20 {
        let run = host.start("/wait").unwrap();
        assert_eq!(epoch.get_or_insert_with(|| run.epoch.clone()), &run.epoch);
        assert_eq!(next(&run), Event::Started);
        assert!(!host.cancel(&stale));
        assert!(host.cancel(&run.id));
        host.cancel(&run.id);
        assert_eq!(next(&run), Event::Cancelling);
        assert_eq!(end(&run), Outcome::Cancelled);
        stale = run.id;
    }
    assert_eq!(end(&host.start("after stop").unwrap()), Outcome::Completed);
}

#[test]
fn malformed_or_unauthorized_worker_never_gets_a_success() {
    for (scenario, error) in [
        ("version", Fault::UnsupportedVersion),
        ("tools", Fault::ToolsetMismatch),
        ("sdk", Fault::Protocol),
        ("sequence", Fault::Protocol),
        ("session", Fault::Protocol),
        ("wrong-run", Fault::Protocol),
        ("bad-epoch", Fault::Protocol),
        ("duplicate", Fault::Protocol),
        ("direction", Fault::Protocol),
        ("unknown", Fault::Protocol),
        ("oversized", Fault::TooLarge),
    ] {
        let host = faulty(scenario);
        let run = host.start("test").unwrap();
        if scenario == "wrong-run" {
            assert_eq!(next(&run), Event::Started);
        }
        assert_eq!(
            next(&run),
            Event::Finished(Outcome::Interrupted(error)),
            "{scenario}"
        );
    }
}

#[test]
fn lost_pipe_requires_explicit_resubmission_and_a_fresh_epoch() {
    let launches = AtomicUsize::new(0);
    let host = Runtime::new(move || {
        Ok(peer(if launches.fetch_add(1, Ordering::Relaxed) == 0 {
            "crash"
        } else {
            "replay"
        }))
    })
    .unwrap();
    let lost = host.start("first").unwrap();
    assert_eq!(next(&lost), Event::Started);
    assert!(matches!(next(&lost), Event::Delta { .. }));
    assert_eq!(end(&lost), Outcome::Interrupted(Fault::WorkerLost));
    let retried = host.start("resubmitted").unwrap();
    assert_ne!(lost.epoch, retried.epoch);
    assert_eq!(next(&retried), Event::Started);
    assert!(matches!(next(&retried), Event::Delta { .. }));
    assert!(matches!(next(&retried), Event::Final { .. }));
    assert_eq!(next(&retried), Event::Finished(Outcome::Completed));
}

#[test]
fn tools_are_denied_and_stop_cannot_turn_into_success() {
    let host = faulty("tool");
    assert_eq!(end(&host.start("test").unwrap()), Outcome::Completed);
    for (scenario, outcome) in [
        ("late-tool", Outcome::Cancelled),
        ("late-success", Outcome::Interrupted(Fault::Protocol)),
    ] {
        let host = faulty(scenario);
        let run = host.start("test").unwrap();
        assert_eq!(next(&run), Event::Started);
        assert!(host.cancel(&run.id));
        assert_eq!(end(&run), outcome);
    }
}

#[test]
fn frozen_worker_is_reaped_within_the_stop_budget() {
    let dir = Sandbox::new();
    let marker = dir.0.join("pid");
    let path = marker.clone();
    let host = Runtime::new(move || {
        let mut cmd = peer("frozen");
        cmd.arg(&path);
        Ok(cmd)
    })
    .unwrap();
    let run = host.start("test").unwrap();
    assert_eq!(next(&run), Event::Started);
    let pid = fs::read_to_string(marker).unwrap();
    let start = Instant::now();
    assert!(host.cancel(&run.id));
    assert_eq!(end(&run), Outcome::Interrupted(Fault::Timeout));
    assert!(start.elapsed() < Duration::from_secs(5));
    let status=Command::new(env!("XIUER_DEV_NODE")).env_remove("NODE_OPTIONS").args([
        "-e","try { process.kill(Number(process.argv[1]), 0); process.exit(1) } catch(e) { if(e.code !== 'ESRCH') process.exit(2) }", &pid
    ]).status().unwrap();
    assert!(status.success());
}

#[test]
fn handshake_timeout_does_not_require_a_reader_event() {
    let host = faulty("silent");
    let start = Instant::now();
    let run = host.start("test").unwrap();
    assert_eq!(
        next(&run),
        Event::Finished(Outcome::Interrupted(Fault::Timeout))
    );
    assert!(start.elapsed() >= Duration::from_secs(10));
}

use xiuer_harness::sessions::{Error as SessionError, Sessions, Snapshot, Update};

fn wait_for_session(sessions: &Sessions, id: &str, state: &str) -> Snapshot {
    let start = Instant::now();
    loop {
        let view = sessions.snapshot(id).unwrap();
        if view.run.as_ref().is_some_and(|r| r.state == state) {
            return view;
        }
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "waiting for {state}"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn client_request_replays_survive_completion_and_never_queue_a_second_run() {
    let sandbox = Sandbox::new();
    let service = sandbox.open();
    let book = &service.sessions;
    let host = &service.harness;
    let a = book.open("example").unwrap().session_id;
    let b = book.open("other").unwrap().session_id;
    for text in ["　 ", &"你".repeat(10923)] {
        assert_eq!(
            book.start(host, &a, "id", text),
            Err(SessionError::BadRequest)
        );
    }
    assert!(book.snapshot(&a).unwrap().messages.is_empty());
    let accepted = book.start(host, &a, "id", "/wait").unwrap();
    wait_for_session(book, &a, "running");
    assert_eq!(
        book.start(host, &a, "id", "/wait").unwrap().run_id,
        accepted.run_id
    );
    assert_eq!(
        book.start(host, &a, "id", "different"),
        Err(SessionError::BadRequest)
    );
    assert_eq!(book.start(host, &b, "id", "other"), Err(SessionError::Busy));
    assert_eq!(
        book.cancel(host, &b, &accepted.run_id),
        Err(SessionError::BadRequest)
    );
    assert_eq!(book.active().as_deref(), Some(a.as_str()));
    for _ in 0..2 {
        assert!(
            book.cancel(host, &a, &accepted.run_id)
                .unwrap()
                .stop_requested
        );
    }
    let stopped = wait_for_session(book, &a, "cancelled");
    assert_eq!(stopped.messages.len(), 1);
    assert!(book.snapshot(&b).unwrap().messages.is_empty());
    let next = book
        .start(host, &b, "id", &("你".repeat(10922) + "ab"))
        .unwrap();
    assert_ne!(next.run_id, accepted.run_id);
    assert_eq!(
        book.start(host, &a, "id", "/wait").unwrap(),
        stopped.run.unwrap()
    );
    assert_eq!(book.active().as_deref(), Some(b.as_str()));
    assert_eq!(wait_for_session(book, &b, "completed").messages.len(), 2);
    assert!(book.active().is_none());
}

#[test]
fn snapshot_then_subscribe_replays_the_gap_and_final_replaces_partial_text() {
    let sandbox = Sandbox::new();
    let service = sandbox.open();
    let book = &service.sessions;
    let id = book.open("example").unwrap().session_id;
    let run = book
        .start(&service.harness, &id, "request", "/retry")
        .unwrap();
    let before = wait_for_session(book, &id, "running");
    let after = wait_for_session(book, &id, "completed");
    let (tx, rx) = std::sync::mpsc::channel();
    book.subscribe(&id, before.revision, move |e| tx.send(e).is_ok())
        .unwrap();
    let changes: Vec<_> = rx.try_iter().collect();
    assert_eq!(changes.len() as u64, after.revision - before.revision);
    for (i, change) in changes.iter().enumerate() {
        assert_eq!(change.session_id, id);
        assert_eq!(change.run_id, run.run_id);
        assert_eq!(change.revision, before.revision + i as u64 + 1);
    }
    assert!(
        changes
            .iter()
            .any(|e| matches!(&e.update, Update::Run {run,..} if run.attempt == Some(1)))
    );
    assert_eq!(
        changes
            .iter()
            .filter(|e| matches!(e.update, Update::Final { .. }))
            .count(),
        1
    );
    assert_eq!(after.messages.len(), 2);
    assert_eq!(
        after.messages[1].text,
        "这是离线模拟回复。请求已通过本机管道完成。"
    );
    assert_eq!(book.snapshot(&id).unwrap().revision, after.revision);
    assert_eq!(
        book.subscribe(&id, after.revision + 1, |_| true),
        Err(SessionError::Resync)
    );
}

#[test]
fn expired_event_history_requires_a_snapshot_and_crashes_are_visible() {
    let book = Sessions::default();
    let id = book.open("example").unwrap().session_id;
    let host = faulty("crash");
    book.start(&host, &id, "first", "lost").unwrap();
    let lost = wait_for_session(&book, &id, "interrupted");
    assert!(lost.run.unwrap().reason.is_some());
    assert_eq!(lost.messages[1].text, "unfinished");
    let stream = faulty("stream");
    book.start(&stream, &id, "retry", "retry").unwrap();
    let restored = wait_for_session(&book, &id, "completed");
    assert_eq!(restored.messages.len(), 4);
    assert_eq!(restored.messages[3].text.chars().count(), 10000);
    assert_eq!(book.subscribe(&id, 0, |_| true), Err(SessionError::Resync));
    assert!(book.subscribe(&id, restored.revision, |_| true).is_ok());
}

#[test]
fn a_stopping_job_keeps_the_global_slot_until_the_terminal_receipt() {
    let book = Sessions::default();
    let host = faulty("frozen");
    let a = book.open("a").unwrap().session_id;
    let b = book.open("b").unwrap().session_id;
    let run = book.start(&host, &a, "client", "hold").unwrap();
    wait_for_session(&book, &a, "running");
    for _ in 0..2 {
        assert_eq!(
            book.cancel(&host, &a, &run.run_id).unwrap().state,
            "cancelling"
        );
    }
    assert_eq!(
        book.start(&host, &b, "id", "blocked"),
        Err(SessionError::Busy)
    );
    assert_eq!(book.snapshot(&b).unwrap().revision, 0);
    assert_eq!(
        book.start(&host, &a, "client", "hold").unwrap().state,
        "cancelling"
    );
    wait_for_session(&book, &a, "interrupted");
    assert!(book.active().is_none());
}

use std::sync::Arc;
use xiuer_harness::provider::{DISCLOSURE, Model};

fn provider_runtime(dir: &Sandbox, scenario: &'static str) -> (Runtime, Arc<AtomicUsize>) {
    let count = Arc::new(AtomicUsize::new(0));
    let launches = count.clone();
    let host = Runtime::with_adapter(dir.0.join("private"), move |model| {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut cmd = Command::new(env!("XIUER_DEV_NODE"));
        cmd.current_dir(root)
            .arg(root.join("tests/provider-worker.mjs"))
            .arg((launches.fetch_add(1, Ordering::Relaxed) + 1).to_string())
            .arg(scenario)
            .arg(model.model)
            .env("OPENAI_API_KEY", "untrusted")
            .env("HTTPS_PROXY", "untrusted")
            .env("NODE_OPTIONS", "--invalid-option");
        Ok(cmd)
    })
    .unwrap();
    (host, count)
}

fn online(book: &Sessions, dir: &Sandbox, workspace: &str) -> String {
    book.open_model(
        workspace,
        dir.0.clone(),
        Model::resolve("openai", "gpt-5-mini").unwrap(),
    )
    .unwrap()
    .session_id
}

#[test]
fn consent_is_scoped_and_precedes_credentials_launch_and_recording() {
    let dir = Sandbox::new();
    let (runtime, count) = provider_runtime(&dir, "ok");
    let book = Sessions::default();
    let a = online(&book, &dir, "a");
    let b = online(&book, &dir, "b");
    for (provider, version) in [("openai", "old"), ("mock", DISCLOSURE)] {
        assert_eq!(
            book.decide(&runtime, "a", provider, version, true),
            Err(SessionError::BadRequest)
        );
    }
    assert_eq!(
        Model::resolve("openai", "fixture-v1"),
        Err(SessionError::Model)
    );
    assert_eq!(
        book.start_with(&runtime, &a, "1", "private", || panic!()),
        Err(SessionError::Consent)
    );
    book.decide(&runtime, "a", "openai", DISCLOSURE, true)
        .unwrap();
    assert_eq!(
        book.start_with(&runtime, &b, "1", "private", || panic!()),
        Err(SessionError::Consent)
    );
    assert_eq!(
        book.start(&runtime, &a, "1", "private"),
        Err(SessionError::Credentials)
    );
    assert_eq!(
        book.start_with(&runtime, &a, "1", "private", || Err(SessionError::Storage)),
        Err(SessionError::Storage)
    );
    assert_eq!(count.load(Ordering::Relaxed), 0);
    assert!(book.snapshot(&a).unwrap().messages.is_empty());
    assert!(book.snapshot(&b).unwrap().messages.is_empty());
}

#[test]
fn an_external_key_change_also_prevents_reusing_the_authenticated_process() {
    let dir = Sandbox::new();
    let (runtime, count) = provider_runtime(&dir, "ok");
    let book = Sessions::default();
    let id = online(&book, &dir, "a");
    book.decide(&runtime, "a", "openai", DISCLOSURE, true)
        .unwrap();
    for (i, key) in ["synthetic-first", "synthetic-first", "synthetic-second"]
        .iter()
        .enumerate()
    {
        book.start_with(&runtime, &id, &i.to_string(), "one", || Ok((*key).into()))
            .unwrap();
        wait_for_session(&book, &id, "completed");
    }
    assert_eq!(count.load(Ordering::Relaxed), 2);
}

#[test]
fn rotation_discards_the_old_worker_and_removal_preserves_only_local_messages() {
    let dir = Sandbox::new();
    let (runtime, count) = provider_runtime(&dir, "ok");
    let book = Sessions::default();
    let id = online(&book, &dir, "a");
    let grant = || {
        book.decide(&runtime, "a", "openai", DISCLOSURE, true)
            .unwrap()
    };
    grant();
    book.start_with(&runtime, &id, "1", "one", || Ok("synthetic-first".into()))
        .unwrap();
    let first = wait_for_session(&book, &id, "completed");
    assert_eq!(first.messages.len(), 2);
    let change = book.begin_credential_change(&runtime).unwrap();
    assert_eq!(
        book.start_with(&runtime, &id, "2", "two", || panic!()),
        Err(SessionError::Busy)
    );
    assert!(matches!(
        book.begin_credential_change(&runtime),
        Err(SessionError::Busy)
    ));
    change.changed();
    drop(change);
    assert!(book.grants().is_empty());
    grant();
    book.start_with(&runtime, &id, "2", "two", || Ok("synthetic-second".into()))
        .unwrap();
    wait_for_session(&book, &id, "completed");
    assert_eq!(count.load(Ordering::Relaxed), 2);
    book.begin_credential_change(&runtime).unwrap().changed();
    assert_eq!(
        book.start(&runtime, &id, "3", "three"),
        Err(SessionError::Consent)
    );
    grant();
    assert_eq!(
        book.start(&runtime, &id, "3", "three"),
        Err(SessionError::Credentials)
    );
    assert_eq!(count.load(Ordering::Relaxed), 2);
    let view = book.snapshot(&id).unwrap();
    assert_eq!(view.messages.len(), 4);
    assert!(!serde_json::to_string(&view).unwrap().contains("synthetic"));
}

#[test]
fn revoke_stops_only_the_target_project_and_model_changes_are_idle_and_provider_bound() {
    let dir = Sandbox::new();
    let (runtime, _) = provider_runtime(&dir, "hold");
    let book = Sessions::default();
    let id = online(&book, &dir, "a");
    online(&book, &dir, "b");
    let decide = |project, allow| {
        book.decide(&runtime, project, "openai", DISCLOSURE, allow)
            .unwrap()
    };
    decide("a", true);
    decide("b", true);
    assert!(matches!(
        book.configure(&runtime, &id, "read", "sdk-fixture"),
        Err(SessionError::Model)
    ));
    assert!(matches!(
        book.configure(&runtime, &id, "confirm", "gpt-5-mini"),
        Err(SessionError::BadRequest)
    ));
    let view = book
        .configure(&runtime, &id, "read", "gpt-4.1-mini")
        .unwrap();
    assert_eq!(view.selection.model, "gpt-4.1-mini");
    book.start_with(&runtime, &id, "1", "one", || Ok("synthetic-first".into()))
        .unwrap();
    wait_for_session(&book, &id, "running");
    assert!(matches!(
        book.configure(&runtime, &id, "read", "gpt-5-mini"),
        Err(SessionError::Busy)
    ));
    assert!(matches!(
        book.begin_credential_change(&runtime),
        Err(SessionError::Busy)
    ));
    decide("b", false);
    assert_eq!(book.active(), Some(id.clone()));
    decide("a", false);
    wait_for_session(&book, &id, "cancelled");
    assert_eq!(
        book.start(&runtime, &id, "2", "two"),
        Err(SessionError::Consent)
    );
}

#[test]
fn sdk_tool_calls_reach_rust_for_denial_and_raw_auth_failures_are_redacted() {
    for (scenario, state) in [("tool", "completed"), ("denied", "failed")] {
        let dir = Sandbox::new();
        let (runtime, _) = provider_runtime(&dir, scenario);
        let book = Sessions::default();
        let id = online(&book, &dir, "a");
        book.decide(&runtime, "a", "openai", DISCLOSURE, true)
            .unwrap();
        book.start_with(&runtime, &id, "1", "one", || Ok("synthetic-first".into()))
            .unwrap();
        let view = wait_for_session(&book, &id, state);
        assert!(!serde_json::to_string(&view).unwrap().contains("synthetic"));
        if scenario == "denied" {
            assert!(view.run.unwrap().reason.unwrap().contains("密钥"));
            assert_eq!(view.messages.len(), 1);
        } else {
            assert_eq!(view.messages.len(), 2);
        }
    }
}

fn persistent(host: &DesktopRuntime, project: &Sandbox, name: &str, model: &str) -> String {
    let wid = host.index.remember(name, &project.0, name).unwrap();
    host.sessions
        .open_model(
            &wid,
            project.0.clone(),
            Model::resolve("mock", model).unwrap(),
        )
        .unwrap()
        .session_id
}

fn turn(host: &DesktopRuntime, session: &str, request: &str, text: &str) -> Snapshot {
    host.sessions
        .start(&host.harness, session, request, text)
        .unwrap();
    wait_for_session(&host.sessions, session, "completed")
}

#[test]
fn a08_reopen_branch_switch_and_explicit_continue_without_replay() {
    let data = Sandbox::new();
    let first = Sandbox::new();
    let second = Sandbox::new();
    let host = data.open();
    let a = persistent(&host, &first, "one", "sdk-fixture");
    let b = persistent(&host, &second, "two", "fixture-v1");
    turn(&host, &a, "id1", "第一轮");
    let previous = turn(&host, &a, "id2", "第二轮");
    turn(&host, &b, "id1", "另一项目");
    let before = fs::read(host.index.tree(&a).unwrap()).unwrap();
    drop(host);

    let host = data.open();
    let book = &host.sessions;
    assert_eq!(book.list(), [b.clone(), a.clone()]);
    assert_eq!(book.active(), None);
    assert_eq!(
        book.read(&host.harness, &b).unwrap().messages[0].text,
        "另一项目"
    );
    let restored = book.read(&host.harness, &a).unwrap();
    assert!(!restored.history_error && restored.workspace_available);
    assert_eq!(restored.title, "第一轮");
    assert_eq!(restored.workspace_id, "one");
    assert_eq!(restored.selection.model, "sdk-fixture");
    assert_eq!(restored.revision, previous.revision);
    assert_eq!(restored.run, previous.run);
    assert_eq!(restored.messages.len(), 4);
    for (old, new) in previous.messages.iter().zip(&restored.messages) {
        assert_eq!((old.role, &old.text), (new.role, &new.text));
    }
    assert_eq!(
        book.start(&host.harness, &a, "id2", "第二轮").unwrap(),
        previous.run.unwrap()
    );
    assert_eq!(
        book.start(&host.harness, &a, "id2", "不同文本"),
        Err(SessionError::BadRequest)
    );
    assert_eq!(fs::read(host.index.tree(&a).unwrap()).unwrap(), before);
    assert_eq!(turn(&host, &a, "id3", "第三轮").messages.len(), 6);
    book.start(&host.harness, &b, "id2", "/wait").unwrap();
    let active = wait_for_session(book, &b, "running").run.unwrap();
    assert_eq!(book.read(&host.harness, &a).unwrap().messages.len(), 6);
    assert_eq!(book.active().as_ref(), Some(&b));
    assert!(matches!(book.prepare_clear(&a), Err(SessionError::Busy)));
    book.cancel(&host.harness, &b, &active.run_id).unwrap();
    wait_for_session(book, &b, "cancelled");
    drop(host);

    let host = data.open();
    let restored = host.sessions.read(&host.harness, &a).unwrap();
    assert_eq!(restored.messages.len(), 6);
    assert_eq!(restored.messages[4].text, "第三轮");
    let stopped = host.sessions.read(&host.harness, &b).unwrap();
    assert_eq!(stopped.run.unwrap().state, "cancelled");
    assert_eq!(stopped.messages.len(), 2);
}

#[test]
fn a08_unavailable_workspace_and_mismatched_history_never_rebind() {
    let data = Sandbox::new();
    let project = Sandbox::new();
    let backup = Sandbox::new();
    let host = data.open();
    let old = persistent(&host, &project, "original", "fixture-v1");
    let other = persistent(&host, &project, "same", "fixture-v1");
    turn(&host, &old, "req", "read only");
    turn(&host, &other, "req", "private");
    let history = host.index.tree(&other).unwrap();
    let wrong = fs::read(host.index.tree(&old).unwrap()).unwrap();
    drop(host);
    fs::write(&history, &wrong).unwrap();
    fs::rename(&project.0, backup.0.join("moved")).unwrap();
    fs::create_dir(&project.0).unwrap();
    let host = data.open();
    let restored = host.sessions.read(&host.harness, &old).unwrap();
    assert!(!restored.workspace_available);
    assert_eq!(restored.messages[0].text, "read only");
    assert_eq!(
        host.sessions.start(&host.harness, &old, "new", "send"),
        Err(SessionError::Workspace)
    );
    assert_eq!(
        host.index.remember("new", &project.0, "new").unwrap(),
        "new"
    );
    let invalid = host.sessions.read(&host.harness, &other).unwrap();
    assert!(invalid.history_error && invalid.messages.is_empty());
    assert_eq!(
        host.sessions.start(&host.harness, &other, "new", "send"),
        Err(SessionError::History)
    );
    assert_eq!(fs::read(&history).unwrap(), wrong);
    drop(host);
    fs::remove_file(&history).unwrap();
    let host = data.open();
    assert!(
        host.sessions
            .read(&host.harness, &other)
            .unwrap()
            .history_error
    );
    assert!(!history.exists());
}

#[test]
fn a09_cancel_stale_confirmation_and_clear_only_the_selected_archive() {
    let data = Sandbox::new();
    let project = Sandbox::new();
    let source = project.0.join("example.txt");
    fs::write(&source, "untouched").unwrap();
    let host = data.open();
    let a = persistent(&host, &project, "one", "fixture-v1");
    let b = persistent(&host, &project, "same", "fixture-v1");
    turn(&host, &b, "req", "second");
    turn(&host, &a, "req", "first");
    let path = host.index.tree(&a).unwrap();
    let saved = fs::read(&path).unwrap();
    let other = host.index.tree(&b).unwrap();
    let before = fs::read(&other).unwrap();
    let book = &host.sessions;
    let runtime = &host.harness;
    assert!(
        !book
            .clear(runtime, book.prepare_clear(&a).unwrap(), false)
            .unwrap()
    );
    assert_eq!(fs::read(&path).unwrap(), saved);
    let stale = book.prepare_clear(&a).unwrap();
    book.configure(runtime, &a, "read", "sdk-fixture").unwrap();
    assert_eq!(book.clear(runtime, stale, true), Err(SessionError::Resync));
    assert!(
        book.clear(runtime, book.prepare_clear(&a).unwrap(), true)
            .unwrap()
    );
    assert!(!path.exists());
    assert!(host.index.latest(&a).unwrap().is_none());
    assert!(book.snapshot(&a).is_err());
    drop(host);
    let host = data.open();
    assert_eq!(host.sessions.list(), std::slice::from_ref(&b));
    assert_eq!(
        host.sessions.read(&host.harness, &b).unwrap().title,
        "second"
    );
    assert_eq!(fs::read(&other).unwrap(), before);
    assert_eq!(fs::read_to_string(&source).unwrap(), "untouched");
}

#[test]
fn a08_inspecting_an_online_session_does_not_reuse_consent_or_credentials() {
    let data = Sandbox::new();
    let project = Sandbox::new();
    let id = {
        let host = data.open();
        host.index.remember("a", &project.0, "project").unwrap();
        let (runtime, _) = provider_runtime(&data, "ok");
        let id = online(&host.sessions, &project, "a");
        host.sessions
            .decide(&runtime, "a", "openai", DISCLOSURE, true)
            .unwrap();
        host.sessions
            .start_with(
                &runtime,
                &id,
                "1",
                "sample",
                || Ok("synthetic-first".into()),
            )
            .unwrap();
        wait_for_session(&host.sessions, &id, "completed");
        id
    };
    let host = data.open();
    let (runtime, count) = provider_runtime(&data, "ok");
    let book = &host.sessions;
    assert!(book.grants().is_empty());
    let restored = book.read(&runtime, &id).unwrap();
    assert_eq!(restored.messages.len(), 2);
    assert_eq!(restored.messages[0].text, "sample");
    assert_eq!(
        book.start_with(&runtime, &id, "2", "more", || panic!()),
        Err(SessionError::Consent)
    );
    assert_eq!(count.load(Ordering::Relaxed), 1);
    book.decide(&runtime, "a", "openai", DISCLOSURE, true)
        .unwrap();
    book.start_with(&runtime, &id, "2", "more", || Ok("synthetic-second".into()))
        .unwrap();
    assert_eq!(wait_for_session(book, &id, "completed").messages.len(), 4);
    let tree = fs::read_to_string(host.index.tree(&id).unwrap()).unwrap();
    assert!(!tree.contains("synthetic-"));
}

#[test]
fn a08_exit_during_a_run_preserves_the_last_turn_without_resubmitting() {
    const KEY: &str = "XIUER_TEST_ABRUPT_EXIT";
    if let Some(data) = env::var_os(KEY) {
        let path = Path::new(&data);
        let host = DesktopRuntime::open(path, path).unwrap();
        let id = host.sessions.list().pop().unwrap();
        host.sessions.read(&host.harness, &id).unwrap();
        host.sessions
            .start(&host.harness, &id, "unfinished", "/wait")
            .unwrap();
        wait_for_session(&host.sessions, &id, "running");
        // Simulate process loss. No Rust shutdown, cancellation or terminal receipt.
        std::process::exit(71);
    }
    let data = Sandbox::new();
    let project = Sandbox::new();
    let host = data.open();
    let id = persistent(&host, &project, "workspace", "fixture-v1");
    turn(&host, &id, "done", "completed turn");
    let path = host.index.tree(&id).unwrap();
    let original = fs::read(&path).unwrap();
    drop(host);

    let result = Command::new(env::current_exe().unwrap())
        .args([
            "--exact",
            "a08_exit_during_a_run_preserves_the_last_turn_without_resubmitting",
        ])
        .env(KEY, &data.0)
        .output()
        .unwrap();
    assert_eq!(result.status.code(), Some(71));
    let host = data.open();
    let view = host.sessions.read(&host.harness, &id).unwrap();
    let run = view.run.unwrap();
    assert_eq!(run.state, "interrupted");
    assert_eq!(view.messages.len(), 2);
    assert_eq!(view.messages[0].text, "completed turn");
    assert_eq!(
        host.sessions
            .start(&host.harness, &id, "unfinished", "/wait")
            .unwrap(),
        run
    );
    assert_eq!(host.sessions.active(), None);
    assert_eq!(fs::read(&path).unwrap(), original);
}

#[test]
fn local_qwen_uses_no_cloud_grant_or_key_and_restores_without_fetch() {
    let data = Sandbox::new();
    let project = Sandbox::new();
    let model = Model::resolve("ollama", "qwen3-8b:latest").unwrap();
    for (provider, name) in [
        ("ollama", "qwen3-8b:cloud"),
        ("ollama", "gpt-5-mini"),
        ("openai", model.model),
    ] {
        assert_eq!(Model::resolve(provider, name), Err(SessionError::Model));
    }
    let host = data.open();
    host.index.remember("w", &project.0, "project").unwrap();
    let (runtime, calls) = provider_runtime(&data, "ok");
    let id = host
        .sessions
        .open_model("w", project.0.clone(), model)
        .unwrap()
        .session_id;
    let book = &host.sessions;
    assert!(matches!(
        book.configure(&runtime, &id, "read", "gpt-5-mini"),
        Err(SessionError::Model)
    ));
    assert_eq!(
        book.decide(&runtime, "w", "ollama", DISCLOSURE, true),
        Err(SessionError::BadRequest)
    );
    book.start_with(&runtime, &id, "one", "local input", || panic!("key access"))
        .unwrap();
    let completed = wait_for_session(book, &id, "completed");
    assert_eq!(completed.messages[1].text, "local response");
    assert_eq!(calls.load(Ordering::Relaxed), 1);
    let cloud = online(book, &project, "w");
    assert!(book.snapshot(&cloud).unwrap().messages.is_empty());
    assert_eq!(
        book.start_with(&runtime, &cloud, "two", "cloud input", || panic!()),
        Err(SessionError::Consent)
    );
    assert_eq!(calls.load(Ordering::Relaxed), 1);
    drop(runtime);
    drop(host);
    let host = data.open();
    let (runtime, _) = provider_runtime(&data, "offline");
    let restored = host.sessions.read(&runtime, &id).unwrap();
    assert_eq!(restored.selection, model);
    assert_eq!(restored.messages.len(), 2);
    assert_eq!(restored.messages[1].text, "local response");
    host.sessions.start(&runtime, &id, "two", "failed").unwrap();
    let failed = wait_for_session(&host.sessions, &id, "failed");
    assert!(failed.run.unwrap().reason.unwrap().contains("本机 Ollama"));
    assert_eq!(failed.messages.len(), 3);
    drop(runtime);
    drop(host);
    let host = data.open();
    let (runtime, _) = provider_runtime(&data, "hold");
    let restored = host.sessions.read(&runtime, &id).unwrap();
    assert!(
        restored
            .run
            .unwrap()
            .reason
            .unwrap()
            .contains("本机 Ollama")
    );
    assert_eq!(restored.messages.len(), 2);
    let running = host
        .sessions
        .start(&runtime, &id, "three", "cancel")
        .unwrap();
    wait_for_session(&host.sessions, &id, "running");
    host.sessions
        .cancel(&runtime, &id, &running.run_id)
        .unwrap();
    wait_for_session(&host.sessions, &id, "cancelled");
}

#[test]
fn unavailable_provider_does_not_block_or_rebind_other_local_histories() {
    let data = Sandbox::new();
    let project = Sandbox::new();
    let host = data.open();
    let session = persistent(&host, &project, "one", "fixture-v1");
    let unknown = "a".repeat(32);
    host.index
        .create(&unknown, "one", &"b".repeat(32), "unsupported", "unknown")
        .unwrap();
    drop(host);
    let host = data.open();
    assert_eq!(host.sessions.list(), [session]);
    assert_eq!(host.index.sessions().unwrap().len(), 2);
    assert!(host.sessions.read(&host.harness, &unknown).is_err());
}

#[test]
fn a23_workspace_reads_require_grant_and_only_safe_results_reach_sdk_or_cards() {
    let data = Sandbox::new();
    let project = Sandbox::new();
    let (root, identity) = xiuer_harness::selection(&project.0, &data.0).unwrap();
    for (file, body) in [
        ("visible.txt", "allowed-sentinel"),
        (".env", "forbidden-sentinel"),
        ("binary", "forbidden-sentinel\0"),
    ] {
        fs::write(root.join(file), body).unwrap();
    }
    fs::write(root.join("large"), vec![b'x'; 131073]).unwrap();
    let host = data.open();
    let id = host.index.remember("workspace", &root, "fixture").unwrap();
    let model = Model::resolve("ollama", "qwen3-8b:latest").unwrap();
    let book = &host.sessions;
    let first = book
        .open_model(&id, root.clone(), model)
        .unwrap()
        .session_id;
    let (runtime, _) = provider_runtime(&data, "no-access");
    book.start(&runtime, &first, "before", "check").unwrap();
    let view = wait_for_session(book, &first, "completed");
    assert_eq!(view.tools[0].result_code.as_deref(), Some("DENIED"));
    drop(runtime);

    host.index.authorize(&id, &identity).unwrap();
    let (runtime, _) = provider_runtime(&data, "workspace");
    let session = book
        .open_model(&id, root.clone(), model)
        .unwrap()
        .session_id;
    book.start(&runtime, &session, "after", "SYNTHETIC_READ_PROMPT")
        .unwrap();
    let view = wait_for_session(book, &session, "completed");
    assert_eq!(view.tools.len(), 6);
    for code in ["OK", "DENIED", "INVALID_PATH", "TOO_LARGE", "NOT_TEXT"] {
        assert!(
            view.tools
                .iter()
                .any(|t| t.result_code.as_deref() == Some(code))
        );
    }
    assert_eq!(
        view.tools
            .iter()
            .find(|t| t.name == "workspace_list")
            .unwrap()
            .entry_count,
        Some(3)
    );
    let json = serde_json::to_string(&view).unwrap();
    for private in ["sentinel", "readToken", "../outside", ".env", "sha256"] {
        assert!(!json.contains(private));
    }
    let tree = fs::read_to_string(host.index.tree(&session).unwrap()).unwrap();
    assert!(tree.contains("allowed-sentinel"));
    assert!(!tree.contains("forbidden-sentinel") && !tree.contains("readToken"));
    assert!(tree.contains("SYNTHETIC_READ_PROMPT") && tree.contains("local response"));
    let diagnostic = serde_json::to_string(&book.diagnostics(Some(&session)).unwrap()).unwrap();
    let audit = host.index.root().join("index.sqlite3");
    drop(runtime);
    drop(host);
    let database = fs::read(audit).unwrap();
    for private in [
        "SYNTHETIC_READ_PROMPT",
        "allowed-sentinel",
        "forbidden-sentinel",
        "local response",
        "readToken",
        "../outside",
        ".env",
    ] {
        assert!(!diagnostic.contains(private));
        assert!(
            !database
                .windows(private.len())
                .any(|v| v == private.as_bytes())
        );
    }
    fs::rename(root.join("visible.txt"), root.join("old")).unwrap();
    let moved = project.0.with_extension("moved");
    fs::rename(&project.0, &moved).unwrap();
    fs::create_dir(&project.0).unwrap();
    let host = data.open();
    let (runtime, _) = provider_runtime(&data, "offline");
    let restored = host.sessions.read(&runtime, &session).unwrap();
    assert_eq!(restored.tools, view.tools);
    assert!(!restored.workspace_available);
    assert_eq!(
        host.sessions.start(&runtime, &session, "again", "check"),
        Err(SessionError::Workspace)
    );
    let replacement = host.index.remember("new", &root, "fixture").unwrap();
    assert_ne!(id, replacement);
    assert!(
        !host
            .index
            .workspaces()
            .unwrap()
            .iter()
            .find(|w| w.id == replacement)
            .unwrap()
            .readable
    );
    fs::remove_dir_all(moved).unwrap();
}

const PRACTICE: &str = "把 README.md 中的 npm start 改成 npm run dev。";

#[test]
fn t07_real_sdk_approval_reject_leave_stop_conflict_and_recovery() {
    let data = Sandbox::new();
    let host = data.open();
    let practice = host.index.practice("practice").unwrap();
    let project = Sandbox(practice.root.clone());
    let file = project.0.join("README.md");
    let original = fs::read(&file).unwrap();
    let runtime = &host.harness;
    let book = &host.sessions;
    let model = Model::resolve("mock", "sdk-fixture").unwrap();
    let ordinary = Sandbox::new();
    host.index
        .remember("ordinary", &ordinary.0, "temporary")
        .unwrap();
    let normal = book
        .open_model("ordinary", ordinary.0.clone(), model)
        .unwrap();
    assert!(matches!(
        book.configure(runtime, &normal.session_id, "confirm", model.model),
        Err(SessionError::BadRequest)
    ));
    let id = book
        .open_model(&practice.id, project.0.clone(), model)
        .unwrap()
        .session_id;
    assert_eq!(
        book.snapshot(&id).unwrap().mode,
        xiuer_harness::AccessMode::Read
    );
    let confirm = book
        .configure(runtime, &id, "confirm", model.model)
        .unwrap();
    assert_eq!(confirm.mode, xiuer_harness::AccessMode::Confirm);
    for action in ["reject", "leave", "stop", "conflict", "approve"] {
        book.start(runtime, &id, action, PRACTICE).unwrap();
        let pending = wait_for_session(book, &id, "awaiting_approval");
        let approval = pending.pending_approval.clone().unwrap();
        assert_eq!(approval.path, "README.md");
        assert_eq!(approval.diff.removed, ["npm start"]);
        assert_eq!(approval.diff.added, ["npm run dev"]);
        assert!(book.configure(runtime, &id, "read", model.model).is_err());
        assert!(!runtime.decide_approval("other", &approval.approval_id, true));
        assert_eq!(fs::read(&file).unwrap(), original);
        let run = pending.run.unwrap().run_id;
        match action {
            "leave" => {
                runtime.focus(&normal.session_id).unwrap();
                runtime.focus(&id).unwrap();
            }
            "stop" => {
                book.cancel(runtime, &id, &run).unwrap();
            }
            "reject" => assert!(runtime.decide_approval("main", &approval.approval_id, false)),
            "conflict" => {
                // Separate process emulates an editor saving after the preview.
                assert!(
                    Command::new(env!("XIUER_DEV_NODE"))
                        .args([
                            "-e",
                            "require('fs').writeFileSync(process.argv[1], 'external')"
                        ])
                        .arg(&file)
                        .status()
                        .unwrap()
                        .success()
                );
                assert!(runtime.decide_approval("main", &approval.approval_id, true));
            }
            _ => assert!(runtime.decide_approval("main", &approval.approval_id, true)),
        }
        assert!(!runtime.decide_approval("main", &approval.approval_id, true));
        let final_state = if action == "stop" {
            "cancelled"
        } else {
            "completed"
        };
        let view = wait_for_session(book, &id, final_state);
        assert!(view.pending_approval.is_none());
        let card = view.tools.last().unwrap();
        assert_eq!(card.name, "workspace_patch");
        assert_eq!(
            card.result_code.as_deref(),
            Some(match action {
                "stop" => "CANCELLED",
                "conflict" => "CONFLICT",
                "approve" => "OK",
                _ => "DENIED",
            })
        );
        if action == "approve" {
            assert_eq!(view.file_outcome.as_deref(), Some("verified"));
            assert!(card.operation_id.is_some());
            assert_eq!(fs::read_to_string(&file).unwrap(), "## 启动\nnpm run dev\n");
        } else {
            assert_eq!(view.file_outcome.as_deref(), Some("unchanged"));
            if action == "conflict" {
                assert_eq!(fs::read_to_string(&file).unwrap(), "external");
                fs::write(&file, &original).unwrap();
            } else {
                assert_eq!(fs::read(&file).unwrap(), original);
            }
        }
    }
    let view = book.snapshot(&id).unwrap();
    assert_eq!(view.tools.len(), 10);
    assert!(book.configure(runtime, &id, "read", model.model).is_ok());
    drop(host);
    let host = data.open();
    let restored = host.sessions.read(&host.harness, &id).unwrap();
    assert_eq!(restored.file_outcome.as_deref(), Some("verified"));
    assert_eq!(restored.mode, xiuer_harness::AccessMode::Read);
    assert!(restored.pending_approval.is_none());
    assert_eq!(restored.tools, view.tools);
    assert!(
        !fs::read_to_string(host.index.tree(&id).unwrap())
            .unwrap()
            .contains("readToken")
    );
}

#[test]
fn t08_ordinary_access_requires_a_real_grant_and_confirm_does_not_survive_restart() {
    let data = Sandbox::new();
    let project = Sandbox::new();
    let host = data.open();
    let (root, identity) = xiuer_harness::selection(&project.0, &data.0).unwrap();
    let workspace = host.index.remember("normal", &root, "normal").unwrap();
    let model = xiuer_harness::provider::QWEN;
    let session = host
        .sessions
        .open_model(&workspace, root.clone(), model)
        .unwrap()
        .session_id;
    let configure = || {
        host.sessions
            .configure(&host.harness, &session, "confirm", model.model)
    };
    assert!(configure().is_err());
    host.index.authorize(&workspace, &identity).unwrap();
    let fixture = Model::resolve("mock", "sdk-fixture").unwrap();
    let other = host
        .sessions
        .open_model(&workspace, root, fixture)
        .unwrap()
        .session_id;
    assert!(
        host.sessions
            .configure(&host.harness, &other, "confirm", fixture.model)
            .is_err()
    );
    assert_eq!(
        configure().unwrap().mode,
        xiuer_harness::AccessMode::Confirm
    );
    drop(host);
    let host = data.open();
    assert_eq!(
        host.sessions.snapshot(&session).unwrap().mode,
        xiuer_harness::AccessMode::Read
    );
    assert!(host.index.reviews().unwrap().is_empty());
}

#[cfg(any(windows, target_os = "macos"))]
#[test]
fn a20_native_review_preserves_the_file_and_resets_all_sessions_to_read() {
    let data = Sandbox::new();
    let host = data.open();
    let practice = host.index.practice("project").unwrap();
    let project = Sandbox(practice.root);
    let file = project.0.join("README.md");
    let original = fs::read(&file).unwrap();
    #[cfg(windows)]
    fs::write(project.0.join("README.md:example"), "test").unwrap();
    #[cfg(target_os = "macos")]
    assert!(
        Command::new("/usr/bin/xattr")
            .args(["-w", "test.xiuer", "test"])
            .arg(&file)
            .status()
            .unwrap()
            .success()
    );
    let model = Model::resolve("mock", "sdk-fixture").unwrap();
    let book = &host.sessions;
    let runtime = &host.harness;
    let open = || {
        let s = book
            .open_model(&practice.id, project.0.clone(), model)
            .unwrap()
            .session_id;
        book.configure(runtime, &s, "confirm", model.model).unwrap();
        s
    };
    let (id, other) = (open(), open());
    book.start(runtime, &id, "review", PRACTICE).unwrap();
    let pending = wait_for_session(book, &id, "awaiting_approval");
    assert!(runtime.decide_approval("main", &pending.pending_approval.unwrap().approval_id, true));
    let view = wait_for_session(book, &id, "completed");
    assert_eq!(view.file_outcome.as_deref(), Some("needs_review"));
    assert_eq!(view.mode, xiuer_harness::AccessMode::Read);
    let ticket = host.index.reviews().unwrap().pop().unwrap();
    assert!(!book.acknowledge(runtime, &ticket, false).unwrap());
    assert!(matches!(
        book.start(runtime, &other, "blocked", PRACTICE),
        Err(SessionError::Review)
    ));
    assert!(matches!(book.prepare_clear(&id), Err(SessionError::Review)));
    assert!(book.acknowledge(runtime, &ticket, true).unwrap());
    assert_eq!(
        book.snapshot(&other).unwrap().mode,
        xiuer_harness::AccessMode::Read
    );
    assert_eq!(
        book.snapshot(&id).unwrap().file_outcome.as_deref(),
        Some("acknowledged")
    );
    assert!(book.prepare_clear(&id).is_ok());
    assert_eq!(fs::read(file).unwrap(), original);
    assert!(host.index.reviews().unwrap().is_empty());
}

#[test]
fn a22_route_changes_retire_only_idle_workers_and_never_fall_back() {
    use xiuer_harness::network::{Problem, Route};
    let dir = Sandbox::new();
    let (runtime, launches) = provider_runtime(&dir, "switch");
    let source = Arc::new(AtomicUsize::new(0));
    let flag = source.clone();
    let book = Sessions::default().with_system_proxy(move || match flag.load(Ordering::SeqCst) {
        0 => Ok(Route::direct()),
        1 => Route::manual("http=other.invalid:80;https=system.invalid:8181", "<local>"),
        2 => Route::manual("system.invalid:8282", ""),
        _ => Err(Problem::Automatic),
    });
    let id = online(&book, &dir, "a");
    book.decide(&runtime, "a", "openai", DISCLOSURE, true)
        .unwrap();
    let run = |step: &str, expected: &str, count| {
        book.start_with(&runtime, &id, step, "SYNTHETIC_PROMPT", || {
            Ok("synthetic-first".into())
        })
        .unwrap();
        wait_for_session(&book, &id, "completed");
        let status = serde_json::to_value(book.diagnostics(Some(&id)).unwrap()).unwrap();
        assert_eq!(status["last"]["source"], expected);
        assert_eq!(status["last"]["auth"], "accepted");
        assert_eq!(status["last"]["stream"], "completed");
        assert_eq!(launches.load(Ordering::Relaxed), count);
        for token in [
            ".invalid",
            "synthetic-first",
            "SYNTHETIC_PROMPT",
            "离线模拟回复",
        ] {
            assert!(!status.to_string().contains(token));
        }
    };
    run("1", "direct", 1);
    source.store(1, Ordering::SeqCst);
    run("2", "system", 2);
    run("3", "system", 2);
    book.set_proxy(Some("manual.invalid:8484")).unwrap();
    source.store(2, Ordering::SeqCst);
    let before = serde_json::to_value(book.diagnostics(Some(&id)).unwrap()).unwrap();
    assert_eq!(before["last"]["source"], "system");
    assert_eq!(before["onlineSource"], "application");
    run("4", "application", 3);
    book.set_proxy(Some("manual.invalid:8585")).unwrap();
    run("5", "application", 4);
    book.set_proxy(None).unwrap();
    run("6", "system", 5);
    source.store(3, Ordering::SeqCst);
    assert_eq!(
        book.start_with(&runtime, &id, "7", "test", || panic!(
            "blocked before credential"
        )),
        Err(SessionError::Proxy(Problem::Automatic))
    );
    assert_eq!(launches.load(Ordering::Relaxed), 5);
    source.store(0, Ordering::SeqCst);
    run("7", "direct", 6);
}

#[test]
fn a22_busy_rejects_route_changes_and_qwen_never_gets_the_proxy() {
    use xiuer_harness::provider::QWEN;
    let dir = Sandbox::new();
    let book = Sessions::default();
    book.set_proxy(Some("manual.invalid:8484")).unwrap();
    let id = book
        .open_model("a", dir.0.clone(), QWEN)
        .unwrap()
        .session_id;
    let (runtime, _) = provider_runtime(&dir, "hold");
    let run = book.start(&runtime, &id, "first", "fixture").unwrap();
    wait_for_session(&book, &id, "running");
    assert_eq!(book.set_proxy(None), Err(SessionError::Busy));
    book.cancel(&runtime, &id, &run.run_id).unwrap();
    wait_for_session(&book, &id, "cancelled");
    let report = serde_json::to_value(book.diagnostics(Some(&id)).unwrap()).unwrap();
    assert_eq!(report["onlineSource"], "application");
    assert_eq!(report["last"]["source"], "loopback");
    assert_eq!(report["last"]["auth"], "notRequired");
    assert_eq!(report["last"]["stream"], "cancelled");
}

#[test]
fn a23_proxy_failures_do_not_disclose_keys_content_or_endpoints_in_diagnostics_or_audit() {
    let data = Sandbox::new();
    let project = Sandbox::new();
    let host = data.open();
    let book = &host.sessions;
    let (runtime, launches) = provider_runtime(&data, "proxy-auth");
    host.index.remember("a", &project.0, "project").unwrap();
    let id = online(book, &project, "a");
    book.set_proxy(Some("manual.invalid:8484")).unwrap();
    book.decide(&runtime, "a", "openai", DISCLOSURE, true)
        .unwrap();
    book.start_with(&runtime, &id, "first", "SYNTHETIC_PROMPT", || {
        Ok("synthetic-first".into())
    })
    .unwrap();
    let state = wait_for_session(book, &id, "failed");
    assert_eq!(launches.load(Ordering::Relaxed), 1);
    let report = serde_json::to_value(book.diagnostics(Some(&id)).unwrap()).unwrap();
    assert_eq!(report["last"]["stream"], "proxyAuth");
    assert_eq!(report["last"]["auth"], "unverified");
    assert_eq!(report["last"]["sdkReady"], true);
    let audit = host.index.tools(&id).unwrap();
    let view = serde_json::json!([report, state.run, audit]).to_string();
    let root = host.index.root().to_owned();
    drop(runtime);
    drop(host);
    let mut found = false;
    for entry in fs::read_dir(&root).unwrap() {
        let path = entry.unwrap().path();
        if !path.is_file() {
            continue;
        }
        let bytes = fs::read(path).unwrap();
        let disk = String::from_utf8_lossy(&bytes);
        found |= disk.contains("PROXY_AUTH_REQUIRED");
        for token in [
            "synthetic-first",
            "SYNTHETIC_STDERR",
            "SYNTHETIC_BODY",
            "SYNTHETIC_PROMPT",
            "manual.invalid",
        ] {
            assert!(!view.contains(token) && !disk.contains(token));
        }
    }
    assert!(
        found,
        "audit should contain only the controlled failure code"
    );
    let reopened = data.open();
    let report = serde_json::to_value(reopened.sessions.diagnostics(Some(&id)).unwrap()).unwrap();
    assert_eq!(report["onlineSource"], "direct");
    assert!(report["last"].is_null());
}

#[test]
fn a23_diagnostics_require_consent_and_cannot_reuse_history_tools_or_credentials() {
    let data = Sandbox::new();
    let project = Sandbox::new();
    fs::write(project.0.join("private.txt"), "secret-marker").unwrap();
    let host = data.open();
    host.index.remember("a", &project.0, "project").unwrap();
    let book = &host.sessions;
    let id = online(book, &project, "a");
    let model = book.snapshot(&id).unwrap().selection;
    let (runtime, count) = provider_runtime(&data, "diagnostic");
    assert_eq!(
        book.check_network(&runtime, &id, model, || panic!("without consent")),
        Err(SessionError::Consent)
    );
    assert_eq!(
        book.check_network(&runtime, &id, xiuer_harness::provider::QWEN, || panic!()),
        Err(SessionError::Model)
    );
    assert_eq!(count.load(Ordering::Relaxed), 0);
    book.decide(&runtime, "a", "openai", DISCLOSURE, true)
        .unwrap();
    assert_eq!(
        book.check_network(&runtime, &id, model, || Err(SessionError::Credentials)),
        Err(SessionError::Credentials)
    );
    let (chat, _) = provider_runtime(&data, "ok");
    book.start_with(&chat, &id, "message", "SYNTHETIC_PRIVATE_CHAT", || {
        Ok("synthetic-first".into())
    })
    .unwrap();
    let before = wait_for_session(book, &id, "completed");
    drop(chat);
    let file = host.index.tree(&id).unwrap();
    let bytes = fs::read(&file).unwrap();
    book.check_network(&runtime, &id, model, || Ok("synthetic-first".into()))
        .unwrap();
    assert_eq!(count.load(Ordering::Relaxed), 1);
    let status = serde_json::to_value(book.diagnostics(Some(&id)).unwrap()).unwrap();
    assert_eq!(status["last"]["diagnostic"], true);
    assert_eq!(status["last"]["stream"], "completed");
    assert_eq!(status["last"]["auth"], "accepted");
    assert!(!status.to_string().contains("SYNTHETIC_PRIVATE_CHAT"));
    assert_eq!(fs::read(file).unwrap(), bytes);
    let after = book.snapshot(&id).unwrap();
    assert_eq!(after.revision, before.revision);
    assert_eq!(after.run, before.run);
    assert!(after.tools.is_empty());
}

#[test]
fn a22_revoke_and_stop_both_terminate_an_isolated_network_check() {
    for revoke in [true, false] {
        let data = Sandbox::new();
        let (runtime, _) = provider_runtime(&data, "hold");
        let book = Sessions::default();
        let id = online(&book, &data, "a");
        let model = book.snapshot(&id).unwrap().selection;
        book.decide(&runtime, "a", "openai", DISCLOSURE, true)
            .unwrap();
        let report = || serde_json::to_value(book.diagnostics(Some(&id)).unwrap()).unwrap();
        std::thread::scope(|scope| {
            let job = scope.spawn(|| {
                book.check_network(&runtime, &id, model, || Ok("synthetic-first".into()))
            });
            let deadline = Instant::now() + Duration::from_secs(10);
            while report()["checking"] != true {
                assert!(Instant::now() < deadline);
                std::thread::sleep(Duration::from_millis(10));
            }
            assert_eq!(book.set_proxy(None), Err(SessionError::Busy));
            assert_eq!(
                book.start(&runtime, &id, "another", "another"),
                Err(SessionError::Busy)
            );
            if revoke {
                book.decide(&runtime, "a", "openai", DISCLOSURE, false)
                    .unwrap();
            } else {
                book.cancel_check(&runtime, Some(&id)).unwrap();
            }
            job.join().unwrap().unwrap();
        });
        assert_eq!(report()["last"]["stream"], "cancelled");
        assert_eq!(report()["checking"], false);
        assert!(book.snapshot(&id).unwrap().messages.is_empty());
    }
}
