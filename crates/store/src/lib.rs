//! Rust owns the index. Only the adapter interprets Pi's JSONL tree.
mod approvals;
mod recovery;
pub use recovery::ReviewNotice;
mod paths;
mod tools;
pub use tools::Tool;
#[cfg(test)]
mod crash_tests;
#[cfg(test)]
mod tests;
pub use paths::identity;
use rusqlite::{Connection, OptionalExtension, Row, params};
use sha2::{Digest, Sha256};
use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard},
};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    Io,
    Unsafe,
    Schema,
    Review,
    Missing,
}
pub type Result<T> = std::result::Result<T, Error>;
impl From<rusqlite::Error> for Error {
    fn from(_: rusqlite::Error) -> Self {
        Self::Io
    }
}
impl From<io::Error> for Error {
    fn from(_: io::Error) -> Self {
        Self::Io
    }
}

fn now() -> Result<String> {
    OffsetDateTime::now_utc()
        .format(&Rfc3339)
        .map_err(|_| Error::Io)
}

#[derive(Clone)]
pub struct Index {
    db: Arc<Mutex<Connection>>,
    root: PathBuf,
}

#[derive(Clone)]
pub struct Workspace {
    pub id: String,
    pub root: PathBuf,
    pub identity: String,
    pub name: String,
    pub readable: bool,
    pub practice: bool,
}

pub struct Session {
    pub id: String,
    pub workspace_id: String,
    pub pi_id: String,
    pub provider: String,
    pub model: String,
    pub revision: u64,
    pub updated_at: String,
    pub has_history: bool,
}
pub struct Run {
    pub id: String,
    pub state: String,
    pub stopped: bool,
    pub error: Option<String>,
}

fn run(row: &Row<'_>) -> rusqlite::Result<Run> {
    Ok(Run {
        id: row.get(0)?,
        state: row.get(1)?,
        stopped: row.get(2)?,
        error: row.get(3)?,
    })
}

pub fn digest(text: &str) -> Vec<u8> {
    Sha256::digest(text.as_bytes()).to_vec()
}

impl Index {
    pub fn open(data: &Path) -> Result<Self> {
        let root = data.join("history");
        paths::ensure_dir(&root)?;
        paths::ensure_dir(&root.join("pi"))?;
        let file = root.join("index.sqlite3");
        for name in [
            "index.sqlite3",
            "index.sqlite3-wal",
            "index.sqlite3-shm",
            "index.sqlite3-journal",
        ] {
            paths::regular(&root.join(name))?;
        }
        let mut db = Connection::open(file)?;
        db.execute_batch("PRAGMA foreign_keys=ON; PRAGMA trusted_schema=OFF; PRAGMA secure_delete=ON; PRAGMA synchronous=FULL;")?;
        let version: i64 = db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        match version {
            0 => {
                let occupied: bool =
                    db.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_schema)", [], |r| {
                        r.get(0)
                    })?;
                if occupied {
                    return Err(Error::Schema);
                }
                let tx = db.transaction()?;
                tx.execute_batch(include_str!("v1.sql"))?;
                tx.commit()?;
            }
            1 => (),
            _ => return Err(Error::Schema),
        }
        // Never replay a stale task. Preserve the accepted request ID and any review barrier.
        let tx = db.transaction()?;
        let legacy:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='tool_calls' AND sql NOT LIKE '%workspace_patch%')",[],|r|r.get(0))?;
        if legacy {
            tx.execute_batch("ALTER TABLE tool_calls RENAME TO old_tool_calls;")?;
        }
        tx.execute_batch(include_str!("readonly.sql"))?;
        if legacy {
            tx.execute_batch(
                "INSERT INTO tool_calls SELECT * FROM old_tool_calls; DROP TABLE old_tool_calls;",
            )?;
            tx.execute_batch(include_str!("readonly.sql"))?;
        }
        tx.execute_batch(include_str!("approvals.sql"))?;
        tx.execute_batch(include_str!("recovery.sql"))?;
        let at = now()?;
        tx.execute(
            "UPDATE sessions SET revision=revision+1, updated_at=? WHERE id IN
            (SELECT session_id FROM runs WHERE state IN ('starting','running','cancelling'))",
            [&at],
        )?;
        tx.execute(
            "UPDATE runs SET state='interrupted', error_code='RESTART', updated_at=?
            WHERE state IN ('starting','running','cancelling')",
            [&at],
        )?;
        tx.commit()?;
        let pending = db
            .prepare("SELECT id FROM sessions WHERE deleting=1")?
            .query_map([], |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let index = Self {
            db: Arc::new(Mutex::new(db)),
            root,
        };
        index.recover_unfinished()?;
        for id in pending {
            index.clear(&id)?;
        }
        Ok(index)
    }

    fn connection(&self) -> Result<MutexGuard<'_, Connection>> {
        self.db.lock().map_err(|_| Error::Io)
    }
    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn remember(&self, proposed: &str, root: &Path, name: &str) -> Result<String> {
        let identity = identity(root)?;
        let display = root.to_str().ok_or(Error::Unsafe)?;
        Ok(self.connection()?.query_row(
            "INSERT INTO workspaces(id,root,identity,name,opened_at) VALUES(?,?,?,?,?)
              ON CONFLICT(root,identity) DO UPDATE SET opened_at=excluded.opened_at RETURNING id",
            params![proposed, display, identity, name, now()?],
            |row| row.get(0),
        )?)
    }

    pub fn workspaces(&self) -> Result<Vec<Workspace>> {
        let db = self.connection()?;
        let mut query = db.prepare(
            "SELECT id,root,identity,name,EXISTS(
                SELECT 1 FROM workspace_access WHERE workspace_id=w.id AND identity=w.identity
             ),EXISTS(SELECT 1 FROM practice_projects WHERE workspace_id=w.id AND identity=w.identity)
             FROM workspaces w ORDER BY opened_at DESC,rowid DESC",
        )?;
        Ok(query
            .query_map([], |r| {
                Ok(Workspace {
                    id: r.get(0)?,
                    root: PathBuf::from(r.get::<_, String>(1)?),
                    identity: r.get(2)?,
                    name: r.get(3)?,
                    readable: r.get(4)?,
                    practice: r.get(5)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn sessions(&self) -> Result<Vec<Session>> {
        let db = self.connection()?;
        let mut q = db.prepare(
            "SELECT id,workspace_id,pi_id,provider,model,revision,updated_at,has_history
            FROM sessions WHERE deleting=0 ORDER BY updated_at DESC,rowid DESC",
        )?;
        Ok(q.query_map([], |r| {
            Ok(Session {
                id: r.get(0)?,
                workspace_id: r.get(1)?,
                pi_id: r.get(2)?,
                provider: r.get(3)?,
                model: r.get(4)?,
                revision: r.get(5)?,
                updated_at: r.get(6)?,
                has_history: r.get(7)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?)
    }

    pub fn create(
        &self,
        session: &str,
        workspace: &str,
        pi: &str,
        provider: &str,
        model: &str,
    ) -> Result<String> {
        let at = now()?;
        self.connection()?.execute("INSERT INTO sessions(id,workspace_id,pi_id,provider,model,updated_at) VALUES(?,?,?,?,?,?)",
            params![session,workspace,pi,provider,model,at])?;
        Ok(at)
    }

    pub fn configure(&self, id: &str, model: &str, revision: u64) -> Result<String> {
        let at = now()?;
        if self.connection()?.execute(
            "UPDATE sessions SET model=?,revision=?,updated_at=? WHERE id=? AND deleting=0",
            params![model, revision, at, id],
        )? != 1
        {
            return Err(Error::Missing);
        }
        Ok(at)
    }

    pub fn latest(&self, session: &str) -> Result<Option<Run>> {
        Ok(self
            .connection()?
            .query_row(
                "SELECT id,state,stop_requested,error_code FROM runs WHERE session_id=?
            ORDER BY rowid DESC LIMIT 1",
                [session],
                run,
            )
            .optional()?)
    }

    pub fn replay(&self, session: &str, request: &str, text: &str) -> Result<Option<Run>> {
        let previous = self
            .connection()?
            .query_row(
                "SELECT id,state,stop_requested,error_code,input_digest FROM runs
            WHERE session_id=? AND client_request_id=?",
                params![session, request],
                |r| Ok((run(r)?, r.get::<_, Vec<u8>>(4)?)),
            )
            .optional()?;
        match previous {
            Some((_, hash)) if hash != digest(text) => Err(Error::Unsafe),
            _ => Ok(previous.map(|(run, _)| run)),
        }
    }

    pub fn begin(
        &self,
        session: &str,
        id: &str,
        request: &str,
        epoch: &str,
        text: &str,
        revision: u64,
    ) -> Result<()> {
        let mut db = self.connection()?;
        let tx = db.transaction()?;
        let at = now()?;
        if tx.execute(
            "UPDATE sessions SET revision=?,updated_at=? WHERE id=? AND deleting=0",
            params![revision, at, session],
        )? != 1
        {
            return Err(Error::Missing);
        }
        tx.execute("INSERT INTO runs(id,session_id,client_request_id,input_digest,epoch,state,created_at,updated_at)
            VALUES(?,?,?,?,?,'starting',?,?)",params![id,session,request,digest(text),epoch,at,at])?;
        Ok(tx.commit()?)
    }

    pub fn update(
        &self,
        session: &str,
        id: &str,
        state: &str,
        stopped: bool,
        error: Option<&str>,
        revision: u64,
    ) -> Result<String> {
        let mut db = self.connection()?;
        let tx = db.transaction()?;
        let at = now()?;
        if tx.execute(
            "UPDATE runs SET state=?,stop_requested=?,error_code=?,updated_at=? WHERE id=? AND session_id=?",
            params![state, stopped, error, at, id, session],
        )? != 1 {
            return Err(Error::Missing);
        }
        tx.execute("UPDATE sessions SET revision=?,updated_at=?,has_history=has_history OR ?='completed' WHERE id=?",
            params![revision,at,state,session])?;
        tx.commit()?;
        Ok(at)
    }

    pub fn tree(&self, id: &str) -> Result<PathBuf> {
        let [file, _] = paths::leaves(&self.root, id)?;
        paths::regular(&file)?;
        Ok(file)
    }

    fn guard(db: &Connection, id: &str) -> Result<()> {
        let pending: bool = db.query_row(
            "SELECT EXISTS(SELECT 1 FROM runs r LEFT JOIN file_ops f ON r.id=f.run_id
                WHERE r.session_id=? AND (r.state IN ('starting','running','cancelling')
                OR (f.operation_id IS NOT NULL AND (f.checked_at IS NULL OR f.phase NOT IN
                   ('unchanged','verified','target_present','original_present','acknowledged')))))",
            [id],
            |r| r.get(0),
        )?;
        if pending {
            return Err(Error::Review);
        }
        Ok(())
    }

    pub fn can_clear(&self, id: &str) -> Result<()> {
        let db = self.connection()?;
        Self::guard(&db, id)
    }

    pub fn clear(&self, id: &str) -> Result<()> {
        let files = paths::leaves(&self.root, id)?;
        for file in &files {
            paths::regular(file)?;
        }
        {
            let mut db = self.connection()?;
            let tx = db.transaction()?;
            Self::guard(&tx, id)?;
            if tx.execute("UPDATE sessions SET deleting=1 WHERE id=?", [id])? != 1 {
                return Err(Error::Missing);
            }
            tx.commit()?;
        }
        // Idempotent after a crash. No SQLite write transaction spans file I/O.
        for file in &files {
            if paths::regular(file)? {
                fs::remove_file(file)?;
            }
        }
        let mut db = self.connection()?;
        let tx = db.transaction()?;
        Self::guard(&tx, id)?;
        tx.execute("DELETE FROM sessions WHERE id=? AND deleting=1", [id])?;
        Ok(tx.commit()?)
    }
}
