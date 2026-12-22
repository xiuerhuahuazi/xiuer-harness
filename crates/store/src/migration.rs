use crate::{Error, Result, paths};
use rusqlite::{
    Connection,
    backup::{Backup, StepResult},
};
use std::{fs, path::Path};

// Use SQLite's snapshot, including committed WAL pages. Never overwrite a recovery
// copy from an earlier failed attempt, or touch any of the Pi session files.
fn snapshot(db: &Connection, path: &Path) -> Result<()> {
    let mut options = fs::OpenOptions::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.write(true).create_new(true).open(path)?;
    let mut copy = Connection::open(path)?;
    if Backup::new(db, &mut copy)?.step(-1)? != StepResult::Done {
        return Err(Error::Io);
    }
    let check: String = copy.query_row("PRAGMA quick_check(1)", [], |r| r.get(0))?;
    if check != "ok" {
        return Err(Error::Schema);
    }
    Ok(())
}

pub(super) fn upgrade(db: &mut Connection, root: &Path) -> Result<()> {
    let version: i64 = db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    let backup = root.join("pre-v2.sqlite3");
    // Also stop after a crash between commit and cleanup. A stale snapshot must
    // never silently retain history after the user clears it.
    for suffix in ["", "-wal", "-shm", "-journal"] {
        if paths::regular(&root.join(format!("pre-v2.sqlite3{suffix}")))? {
            return Err(Error::Review);
        }
    }
    match version {
        0 => {
            let occupied: bool =
                db.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_schema)", [], |r| {
                    r.get(0)
                })?;
            if occupied {
                return Err(Error::Schema);
            }
        }
        1 => snapshot(db, &backup)?,
        2 => return Ok(()),
        _ => return Err(Error::Schema),
    }
    let tx = db.transaction()?;
    if version == 0 {
        tx.execute_batch(include_str!("v1.sql"))?;
    }
    let legacy: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table'
         AND name='tool_calls' AND sql NOT LIKE '%workspace_patch%')",
        [],
        |r| r.get(0),
    )?;
    if legacy {
        tx.execute_batch("ALTER TABLE tool_calls RENAME TO old_tool_calls;")?;
    }
    tx.execute_batch(include_str!("readonly.sql"))?;
    if legacy {
        tx.execute_batch(
            "INSERT INTO tool_calls SELECT * FROM old_tool_calls; DROP TABLE old_tool_calls;",
        )?;
    }
    tx.execute_batch(include_str!("approvals.sql"))?;
    tx.execute_batch(include_str!("recovery.sql"))?;
    // Reverse index scan also preserves the rowid tie-break on the startup list.
    tx.execute_batch(
        "CREATE INDEX recent_sessions ON sessions(updated_at) WHERE deleting=0;
                      PRAGMA user_version=2;",
    )?;
    tx.commit()?;
    if version == 1 {
        fs::remove_file(backup)?;
    }
    Ok(())
}
