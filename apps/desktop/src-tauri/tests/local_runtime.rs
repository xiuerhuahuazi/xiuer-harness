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
    assert!(matches!(next(&run), Event::Retrying { attempt: 1, .. }));
    assert!(matches!(host.start("another"), Err(Fault::Busy)));
    assert_stream(&run, 2);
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
