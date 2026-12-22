//! Separate processes and databases, with no test hooks in the shipped application.
use super::*;
use std::{
    env,
    process::Command,
    sync::atomic::{AtomicUsize, Ordering},
    thread,
    time::{Duration, Instant},
};
use xiuer_workspace::{Patch, Scope, stage_name};
const SESSION: &str = "0123456789abcdef0123456789abcdef";
const OP: &str = "abcd0123456789abcdef0123456789ab";
const FILE: &str = "README.md";
const BEFORE: &str = "\u{feff}## 启动\r\nnpm start";
const AFTER: &str = "\u{feff}## 启动\r\nnpm run dev";
const KEY: &str = "XIUER_RECOVERY_TEST";

struct Case(PathBuf);
impl Case {
    fn new() -> Self {
        static N: AtomicUsize = AtomicUsize::new(0);
        let dir = env::temp_dir().canonicalize().unwrap().join(format!(
            "xiuer-crash-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&dir).unwrap();
        fs::create_dir(dir.join("private")).unwrap();
        fs::create_dir(dir.join("project")).unwrap();
        fs::write(dir.join("project").join(FILE), BEFORE).unwrap();
        Self(dir)
    }
    fn project(&self) -> PathBuf {
        self.0.join("project")
    }
    fn file(&self) -> PathBuf {
        self.project().join(FILE)
    }
    fn open(&self) -> Index {
        Index::open(&self.0.join("private")).unwrap()
    }
    fn process(&self, stage: &str) -> Command {
        let mut cmd = Command::new(env::current_exe().unwrap());
        cmd.args(["--exact", "crash_tests::child", "--nocapture"])
            .current_dir(&self.0)
            .env(KEY, stage);
        cmd
    }
    fn interrupt(&self, stage: &str) {
        let mut child = self.process(stage).spawn().unwrap();
        let start = Instant::now();
        while !self.0.join("ready").exists() {
            assert!(
                child.try_wait().unwrap().is_none(),
                "child exited before {stage}"
            );
            if start.elapsed() > Duration::from_secs(20) {
                let _ = child.kill();
                let _ = child.wait();
                panic!("checkpoint timeout: {stage}");
            }
            thread::sleep(Duration::from_millis(5));
        }
        child.kill().unwrap();
        assert!(!child.wait().unwrap().success());
    }
}
impl Drop for Case {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

fn seed(base: &Path) -> (Index, Scope, Patch, Tool) {
    let db = Index::open(&base.join("private")).unwrap();
    let root = base.join("project");
    let id = identity(&root).unwrap();
    db.remember("w", &root, "sample").unwrap();
    assert!(!db.can_propose("w", &id, &root).unwrap());
    db.authorize("w", &id).unwrap();
    db.create(SESSION, "w", SESSION, "ollama", "qwen3-8b:latest")
        .unwrap();
    db.begin(SESSION, "r", "req", "e", "example", 1).unwrap();
    let scope = Scope::new(&root, &id, "w", "r").unwrap();
    let doc = scope.read(FILE).unwrap();
    let patch = scope
        .propose(FILE, &doc.read_token, "npm start", "npm run dev")
        .unwrap();
    let tool = Tool {
        run_id: "r".into(),
        tool_call_id: "call".into(),
        name: "workspace_patch".into(),
        path: Some(FILE.into()),
        status: "running".into(),
        result_code: None,
        elapsed_ms: None,
        entry_count: None,
        truncated: None,
        decision: None,
        operation_id: None,
        file_outcome: None,
    };
    db.start_tool(&tool, "example").unwrap();
    db.ask("approval", "r", "call", &patch, 1).unwrap();
    (db, scope, patch, tool)
}

#[test]
fn child() {
    let Ok(at) = env::var(KEY) else { return };
    let base = env::current_dir().unwrap().canonicalize().unwrap();
    assert_eq!(
        base.parent().unwrap(),
        env::temp_dir().canonicalize().unwrap()
    );
    assert!(
        base.file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with("xiuer-crash-")
    );
    let file = base.join("project").join(FILE);
    match at.as_str() {
        "edit" => return fs::write(file, "external").unwrap(),
        "remove" => return fs::remove_file(file).unwrap(),
        "same" => {
            fs::rename(&file, base.join("backup")).unwrap();
            return fs::write(file, BEFORE).unwrap();
        }
        "foreign-stage" => {
            let temp = file.with_file_name(stage_name(OP).unwrap());
            fs::rename(&temp, base.join("backup")).unwrap();
            return fs::write(temp, AFTER).unwrap();
        }
        _ => (),
    }
    let stop = |point: &str| {
        if at == point {
            fs::write(base.join("ready"), point).unwrap();
            loop {
                thread::park();
            }
        }
    };
    let (db, scope, patch, _) = seed(&base);
    stop("approval");
    db.resolve("approval", "r", "approved", Some((OP, &patch)))
        .unwrap();
    stop("intent");
    scope
        .commit(&patch, OP, |id| {
            db.staged(OP, id).unwrap();
            stop("staged");
            Ok(())
        })
        .unwrap();
    stop("replaced");
    db.reconcile(OP, "verified").unwrap();
    stop("persisted");
    panic!("unknown checkpoint");
}

#[test]
fn a19_kill_at_five_boundaries_reopens_without_replay() {
    for (stage, expected, content) in [
        ("approval", "unchanged", BEFORE),
        ("intent", "original_present", BEFORE),
        ("staged", "original_present", BEFORE),
        ("replaced", "target_present", AFTER),
        ("persisted", "verified", AFTER),
    ] {
        let c = Case::new();
        c.interrupt(stage);
        let stamp = fs::metadata(c.file()).unwrap().modified().unwrap();
        assert_eq!(
            c.project().join(stage_name(OP).unwrap()).exists(),
            stage == "staged"
        );
        for _ in 0..2 {
            let db = c.open();
            let run = db.replay(SESSION, "req", "example").unwrap().unwrap();
            assert_eq!(run.state, "interrupted");
            assert_eq!(
                db.file_outcome("r").unwrap().as_deref(),
                Some(expected),
                "{stage}"
            );
            let tools = db.tools(SESSION).unwrap();
            assert_eq!(tools.len(), 1);
            let tool = &tools[0];
            assert_eq!(
                tool.decision.as_deref(),
                Some(if stage == "approval" {
                    "superseded"
                } else {
                    "approved"
                })
            );
            assert_eq!(
                tool.status,
                if stage == "persisted" {
                    "completed"
                } else {
                    "interrupted"
                }
            );
            assert!(db.reviews().unwrap().is_empty());
            assert!(db.can_clear(SESSION).is_ok());
            assert_eq!(fs::read_to_string(c.file()).unwrap(), content);
            assert_eq!(fs::metadata(c.file()).unwrap().modified().unwrap(), stamp);
            assert_eq!(fs::read_dir(c.project()).unwrap().count(), 1);
            assert_eq!(
                db.connection()
                    .unwrap()
                    .query_row("SELECT count(*) FROM file_ops", [], |r| r.get::<_, i32>(0))
                    .unwrap(),
                i32::from(stage != "approval")
            );
        }
    }
}

#[test]
fn a20_foreign_edits_missing_file_and_unknown_identities_require_review() {
    for (action, reason) in [
        ("edit", "EDITED"),
        ("remove", "UNAVAILABLE"),
        ("same", "IDENTITY"),
        ("foreign-stage", "STAGE"),
    ] {
        let c = Case::new();
        c.interrupt(if action == "foreign-stage" {
            "staged"
        } else {
            "intent"
        });
        assert!(c.process(action).status().unwrap().success());
        let original = fs::read(c.file()).ok();
        let db = c.open();
        let root = c.project();
        let id = identity(&root).unwrap();
        assert!(!db.can_propose("w", &id, &root).unwrap());
        assert!(db.can_read("w", &id).unwrap());
        assert_eq!(db.clear(SESSION), Err(Error::Review));
        let ticket = db.reviews().unwrap().pop().unwrap();
        assert_eq!(ticket.reason, reason);
        assert_eq!(ticket.path.as_deref(), Some(FILE));
        assert!(!db.acknowledge(&ticket, false).unwrap());
        drop(db);
        let db = c.open();
        assert_eq!(db.reviews().unwrap(), std::slice::from_ref(&ticket));
        assert!(!db.can_propose("w", &id, &root).unwrap());
        assert!(db.acknowledge(&ticket, true).unwrap());
        assert!(db.acknowledge(&ticket, true).is_err());
        drop(db);
        let db = c.open();
        assert!(db.reviews().unwrap().is_empty());
        assert!(db.can_propose("w", &id, &root).unwrap());
        assert_eq!(
            db.tools(SESSION).unwrap()[0].file_outcome.as_deref(),
            Some("acknowledged")
        );
        assert_eq!(
            db.file_outcome("r").unwrap().as_deref(),
            Some("acknowledged")
        );
        assert_eq!(fs::read(c.file()).ok(), original);
        if action == "foreign-stage" {
            assert_eq!(
                fs::read_to_string(root.join(stage_name(OP).unwrap())).unwrap(),
                AFTER
            );
        }
    }
}

#[test]
fn a21_intent_and_staging_are_mandatory_and_receipts_are_idempotent() {
    let c = Case::new();
    let (db, scope, patch, mut tool) = seed(&c.0);
    db.connection()
        .unwrap()
        .execute_batch("PRAGMA query_only=ON")
        .unwrap();
    assert!(
        db.resolve("approval", "r", "approved", Some((OP, &patch)))
            .is_err()
    );
    assert_eq!(fs::read_to_string(c.file()).unwrap(), BEFORE);
    assert_eq!(fs::read_dir(c.project()).unwrap().count(), 1);
    db.connection()
        .unwrap()
        .execute_batch("PRAGMA query_only=OFF")
        .unwrap();
    db.resolve("approval", "r", "approved", Some((OP, &patch)))
        .unwrap();
    assert!(
        db.resolve("approval", "r", "approved", Some((OP, &patch)))
            .is_err()
    );
    scope
        .commit(&patch, OP, |id| {
            db.staged(OP, id).unwrap();
            Ok(())
        })
        .unwrap();
    let checked = db.reconcile(OP, "verified").unwrap();
    assert_eq!(db.reconcile(OP, "verified").unwrap(), checked);
    assert!(db.reconcile(OP, "unchanged").is_err());
    tool.operation_id = Some(OP.into());
    tool.status = "completed".into();
    tool.decision = Some("approved".into());
    tool.result_code = Some("OK".into());
    db.finish_tool(&tool).unwrap();
    db.finish_tool(&tool).unwrap();
    tool.status = "failed".into();
    assert!(db.finish_tool(&tool).is_err());
    assert_eq!(db.tools(SESSION).unwrap().len(), 1);
    assert_eq!(fs::read_to_string(c.file()).unwrap(), AFTER);
}

#[test]
fn a21_database_failure_after_intent_never_guesses_success() {
    for late in [false, true] {
        let c = Case::new();
        let (db, scope, patch, _) = seed(&c.0);
        db.resolve("approval", "r", "approved", Some((OP, &patch)))
            .unwrap();
        let result = scope.commit(&patch, OP, |id| {
            if !late {
                db.connection()
                    .unwrap()
                    .execute_batch("PRAGMA query_only=ON")
                    .unwrap();
            }
            db.staged(OP, id).map_err(|_| xiuer_workspace::Error::Io)
        });
        assert_eq!(result.is_ok(), late);
        db.connection()
            .unwrap()
            .execute_batch("PRAGMA query_only=ON")
            .unwrap();
        assert!(db.reconcile(OP, "verified").is_err());
        assert_eq!(db.can_clear(SESSION), Err(Error::Review));
        drop(db);
        let db = c.open();
        assert_eq!(
            db.file_outcome("r").unwrap().as_deref(),
            Some(if late {
                "target_present"
            } else {
                "original_present"
            })
        );
        assert_eq!(
            fs::read_to_string(c.file()).unwrap(),
            if late { AFTER } else { BEFORE }
        );
    }
}
