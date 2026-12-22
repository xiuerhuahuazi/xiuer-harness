use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};

const A: &str = "00000000000000000000000000000001";
const B: &str = "00000000000000000000000000000002";
struct Sandbox(PathBuf);
impl Sandbox {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "xiuer-store-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&dir).unwrap();
        fs::create_dir(dir.join("project")).unwrap();
        Self(dir)
    }
    fn open(&self) -> Index {
        Index::open(&self.0).unwrap()
    }
    fn seed(&self) -> Index {
        let index = self.open();
        let root = self.0.join("project");
        assert_eq!(index.remember("w", &root, "project").unwrap(), "w");
        assert_eq!(index.remember("other", &root, "project").unwrap(), "w");
        for id in [A, B] {
            index.create(id, "w", id, "mock", "fixture-v1").unwrap();
            fs::write(index.tree(id).unwrap(), id).unwrap();
        }
        index
            .begin(A, "run", "request", "epoch", "private-sentinel", 1)
            .unwrap();
        index
    }
}
impl Drop for Sandbox {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn fresh_migration_reopen_and_interruption_preserve_identity_and_idempotency() {
    let dir = Sandbox::new();
    let index = dir.seed();
    assert_eq!(index.can_clear(A), Err(Error::Review));
    index.update(A, "run", "cancelling", true, None, 3).unwrap();
    assert!(
        index
            .begin(A, "duplicate", "request", "epoch", "private-sentinel", 8)
            .is_err()
    );
    drop(index);
    let index = dir.open();
    assert_eq!(index.sessions().unwrap().len(), 2);
    let run = index
        .replay(A, "request", "private-sentinel")
        .unwrap()
        .unwrap();
    assert_eq!(run.id, "run");
    assert!(run.stopped);
    assert_eq!(run.state, "interrupted");
    assert_eq!(run.error.as_deref(), Some("RESTART"));
    assert!(matches!(
        index.replay(A, "request", "changed"),
        Err(Error::Unsafe)
    ));
    assert_eq!(
        index
            .sessions()
            .unwrap()
            .iter()
            .find(|s| s.id == A)
            .unwrap()
            .revision,
        4
    );
    let file = index.root.join("index.sqlite3");
    drop(index);
    assert!(
        !fs::read(file)
            .unwrap()
            .windows(b"private-sentinel".len())
            .any(|v| v == b"private-sentinel")
    );
    let index = dir.open();
    assert_eq!(
        index
            .sessions()
            .unwrap()
            .iter()
            .find(|s| s.id == A)
            .unwrap()
            .revision,
        4
    );
    assert_eq!(index.workspaces().unwrap().len(), 1);
}

#[test]
fn unknown_and_unversioned_databases_are_preserved() {
    for version in [0, 3] {
        let dir = Sandbox::new();
        let path = dir.0.join("history");
        fs::create_dir(&path).unwrap();
        let file = path.join("index.sqlite3");
        let db = Connection::open(&file).unwrap();
        db.execute_batch(&format!("CREATE TABLE keep(value TEXT); INSERT INTO keep VALUES('keep'); PRAGMA user_version={version};")).unwrap();
        drop(db);
        let original = fs::read(&file).unwrap();
        assert!(matches!(Index::open(&dir.0), Err(Error::Schema)));
        assert_eq!(fs::read(file).unwrap(), original);
    }
}

#[test]
fn a09_review_barrier_survives_restart_and_is_rechecked_at_deletion() {
    let dir = Sandbox::new();
    let index = dir.seed();
    index.update(A, "run", "completed", false, None, 4).unwrap();
    let tree = index.tree(A).unwrap();
    index.can_clear(A).unwrap();
    index
        .connection()
        .unwrap()
        .execute("INSERT INTO file_ops VALUES ('op','run','intent',NULL)", [])
        .unwrap();
    assert_eq!(index.clear(A), Err(Error::Review));
    drop(index);
    let index = dir.open();
    for (phase, time) in [
        ("intent", None),
        ("needs_review", Some("checked")),
        ("verified", None),
        ("unknown", Some("checked")),
    ] {
        index
            .connection()
            .unwrap()
            .execute(
                "UPDATE file_ops SET phase=?,checked_at=?",
                params![phase, time],
            )
            .unwrap();
        assert_eq!(index.can_clear(A), Err(Error::Review));
        assert_eq!(index.clear(A), Err(Error::Review));
        assert_eq!(fs::read_to_string(&tree).unwrap(), A);
        assert_eq!(index.sessions().unwrap().len(), 2);
    }
    index
        .connection()
        .unwrap()
        .execute(
            "UPDATE file_ops SET phase='verified',checked_at='checked'",
            [],
        )
        .unwrap();
    index.clear(A).unwrap();
    assert!(!tree.exists());
    assert_eq!(index.sessions().unwrap()[0].id, B);
    assert_eq!(
        index
            .connection()
            .unwrap()
            .query_row("SELECT count(*) FROM file_ops", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        0
    );
}

#[test]
fn a09_finish_only_a_confirmed_tombstone_after_partial_deletion() {
    let dir = Sandbox::new();
    let index = dir.seed();
    let leaves = paths::leaves(&index.root, B).unwrap();
    fs::write(&leaves[1], "partial").unwrap();
    index
        .connection()
        .unwrap()
        .execute("UPDATE sessions SET deleting=1 WHERE id=?", [B])
        .unwrap();
    fs::remove_file(&leaves[0]).unwrap();
    drop(index);
    let index = dir.open();
    assert!(!leaves[1].exists());
    assert_eq!(index.sessions().unwrap().len(), 1);
    assert_eq!(fs::read_to_string(index.tree(A).unwrap()).unwrap(), A);
    assert!(matches!(index.clear("../project"), Err(Error::Unsafe)));
    assert!(matches!(index.tree(&"Z".repeat(32)), Err(Error::Unsafe)));
}

#[cfg(unix)]
#[test]
fn a09_symlinks_and_hardlinks_cannot_redirect_history_operations() {
    let dir = Sandbox::new();
    let index = dir.seed();
    let leaf = index.tree(B).unwrap();
    fs::remove_file(&leaf).unwrap();
    let target = dir.0.join("project/keep");
    fs::write(&target, "untouched").unwrap();
    std::os::unix::fs::symlink(&target, &leaf).unwrap();
    assert_eq!(index.tree(B), Err(Error::Unsafe));
    assert_eq!(index.clear(B), Err(Error::Unsafe));
    fs::remove_file(&leaf).unwrap();
    fs::hard_link(&target, &leaf).unwrap();
    assert_eq!(index.clear(B), Err(Error::Unsafe));
    assert_eq!(fs::read_to_string(target).unwrap(), "untouched");
}

#[test]
fn upgrading_v1_preserves_ungranted_projects_and_interrupts_unfinished_tools() {
    let dir = Sandbox::new();
    let index = dir.seed();
    index
        .connection()
        .unwrap()
        .execute_batch("DROP TABLE tool_calls; DROP TABLE workspace_access; DROP INDEX recent_sessions; PRAGMA user_version=1;")
        .unwrap();
    drop(index);
    let index = dir.open();
    assert!(!index.workspaces().unwrap()[0].readable);
    assert!(index.tools(A).unwrap().is_empty());
    assert!(index.authorize("w", "wrong").is_err());
    index.begin(B, "next", "next", "epoch", "text", 1).unwrap();
    let tool = Tool {
        run_id: "next".into(),
        tool_call_id: "c".into(),
        name: "workspace_read".into(),
        path: None,
        status: "running".into(),
        result_code: None,
        elapsed_ms: None,
        entry_count: None,
        truncated: None,
        decision: None,
        operation_id: None,
        file_outcome: None,
    };
    index.start_tool(&tool, "filtered").unwrap();
    assert!(index.start_tool(&tool, "filtered").is_err());
    drop(index);
    let index = dir.open();
    assert_eq!(index.tools(B).unwrap()[0].status, "interrupted");
    assert_eq!(
        index.tools(B).unwrap()[0].result_code.as_deref(),
        Some("RESTART")
    );
    index.clear(B).unwrap();
    assert!(index.tools(B).unwrap().is_empty());
    assert_eq!(index.sessions().unwrap().len(), 1);
}

#[test]
fn t06_tool_history_survives_upgrade_and_a_picker_is_not_a_practice_grant() {
    let dir = Sandbox::new();
    let index = dir.seed();
    let root = xiuer_workspace::create_practice().unwrap();
    let key = identity(&root).unwrap();
    index.remember("picked", &root, "picked").unwrap();
    index.authorize("picked", &key).unwrap();
    {
        let db = index.connection().unwrap();
        db.execute_batch(
            "DROP TABLE tool_calls; DROP TABLE approvals; DROP TABLE practice_projects; DROP INDEX recent_sessions; PRAGMA user_version=1;",
        )
        .unwrap();
        db.execute_batch(&include_str!("readonly.sql").replace(",'workspace_patch'", ""))
            .unwrap();
        db.execute_batch("INSERT INTO tool_calls(run_id,call_id,name,args_digest,status)
            VALUES('run','c','workspace_read',X'01','completed'),('run','d','workspace_list',X'02','running')").unwrap();
    }
    drop(index);
    for _ in 0..2 {
        let index = dir.open();
        assert!(!index.practice_grant("picked", &key, &root).unwrap());
        assert!(index.can_propose("picked", &key, &root).unwrap());
        assert!(index.can_read("picked", &key).unwrap());
        let tools = index.tools(A).unwrap();
        assert_eq!(tools.len(), 2);
        assert_eq!(tools[0].tool_call_id, "c");
        assert_eq!(tools[0].status, "completed");
        assert_eq!(tools[1].status, "interrupted");
        assert_eq!(tools[1].result_code.as_deref(), Some("RESTART"));
    }
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn restart_revokes_pending_approvals_and_blocks_unverified_intents_without_replay() {
    let dir = Sandbox::new();
    let index = dir.open();
    let p = index.practice("w").unwrap();
    assert!(index.can_propose("w", &p.identity, &p.root).unwrap());
    index.create(A, "w", A, "mock", "sdk-fixture").unwrap();
    index.begin(A, "run", "req", "epoch", "test", 1).unwrap();
    let scope = xiuer_workspace::Scope::new(&p.root, &p.identity, "w", "run").unwrap();
    let token = scope.read("README.md").unwrap().read_token;
    let patch = scope
        .propose("README.md", &token, "npm start", "change-sentinel")
        .unwrap();
    index.ask("pending", "run", "first", &patch, 1).unwrap();
    index.ask("granted", "run", "second", &patch, 2).unwrap();
    // Simulate a pre-T08 index, which has no staging or path evidence.
    index
        .connection()
        .unwrap()
        .execute_batch(
            "UPDATE approvals SET decision='approved',operation_id='operation' WHERE id='granted';
        INSERT INTO file_ops VALUES('operation','run','intent',NULL);",
        )
        .unwrap();
    assert!(
        index
            .resolve("granted", "run", "approved", Some(("duplicate", &patch)))
            .is_err()
    );
    let file = index.root.join("index.sqlite3");
    drop(index);
    let index = dir.open();
    assert_eq!(
        index.resolve("pending", "run", "approved", Some(("late", &patch))),
        Err(Error::Missing)
    );
    assert_eq!(
        index.file_outcome("run").unwrap().as_deref(),
        Some("needs_review")
    );
    assert_eq!(index.can_clear(A), Err(Error::Review));
    assert!(!index.can_propose("w", &p.identity, &p.root).unwrap());
    assert_eq!(
        scope.read("README.md").unwrap().text,
        "## 启动\nnpm start\n"
    );
    drop(index);
    for secret in ["change-sentinel", "npm start", &token] {
        assert!(
            !fs::read(&file)
                .unwrap()
                .windows(secret.len())
                .any(|b| b == secret.as_bytes())
        );
    }
    fs::remove_dir_all(p.root).unwrap();
}

#[test]
fn a26_failed_migration_rolls_back_and_retains_a_restorable_snapshot() {
    let dir = Sandbox::new();
    let index = dir.seed();
    let tree = index.tree(A).unwrap();
    let root = dir.0.join("history");
    let path = root.join("index.sqlite3");
    let backup = root.join("pre-v2.sqlite3");
    // Keep the index name occupied to force failure after creating the extension.
    index
        .connection()
        .unwrap()
        .execute_batch("DROP TABLE workspace_access; PRAGMA user_version=1;")
        .unwrap();
    drop(index);
    let writer = Connection::open(&path).unwrap();
    writer
        .execute_batch("PRAGMA journal_mode=WAL; UPDATE workspaces SET name='wal';")
        .unwrap();
    assert!(Index::open(&dir.0).is_err());
    drop(writer);
    for file in [&path, &backup] {
        let db = Connection::open(file).unwrap();
        let state: (i64, String, bool) = db.query_row(
            "SELECT user_version, name, EXISTS(SELECT 1 FROM sqlite_schema WHERE name='workspace_access')
             FROM pragma_user_version, workspaces", [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        ).unwrap();
        assert_eq!(state, (1, "wal".into(), false));
    }
    assert!(matches!(Index::open(&dir.0), Err(Error::Review)));
    assert_eq!(fs::read_to_string(&tree).unwrap(), A);
    fs::rename(path.clone(), root.join("failed.sqlite3")).unwrap();
    fs::rename(&backup, &path).unwrap();
    Connection::open(path)
        .unwrap()
        .execute_batch("DROP INDEX recent_sessions;")
        .unwrap();
    let restored = dir.open();
    assert_eq!(restored.sessions().unwrap().len(), 2);
    assert_eq!(restored.workspaces().unwrap()[0].name, "wal");
    assert!(!backup.exists());
    assert_eq!(fs::read_to_string(tree).unwrap(), A);
}

#[test]
fn a26_stale_upgrade_copy_is_never_overwritten_or_ignored() {
    let dir = Sandbox::new();
    drop(dir.seed());
    let file = dir.0.join("history/pre-v2.sqlite3");
    fs::write(&file, b"recovery").unwrap();
    assert!(matches!(Index::open(&dir.0), Err(Error::Review)));
    assert_eq!(fs::read(&file).unwrap(), b"recovery");
}
