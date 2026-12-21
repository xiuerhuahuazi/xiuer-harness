use crate::{Error, Index, Result, Workspace, now};
use rusqlite::{OptionalExtension, params};
use xiuer_workspace::{Patch, create_practice, is_practice, selection};

impl Index {
    pub fn practice(&self, id: &str) -> Result<Workspace> {
        let root = create_practice().map_err(|_| Error::Io)?;
        let (root, identity) = selection(&root, self.root.parent().ok_or(Error::Unsafe)?)
            .map_err(|_| Error::Unsafe)?;
        let id = self.remember(id, &root, "审批练习项目")?;
        self.authorize(&id, &identity)?;
        self.connection()?.execute(
            "INSERT INTO practice_projects(workspace_id,identity) VALUES(?,?)",
            params![id, identity],
        )?;
        Ok(Workspace {
            id,
            name: "审批练习项目".into(),
            root,
            identity,
            readable: true,
            practice: true,
        })
    }

    pub fn can_propose(
        &self,
        workspace: &str,
        identity: &str,
        root: &std::path::Path,
    ) -> Result<bool> {
        if !is_practice(root) || crate::identity(root).as_deref() != Ok(identity) {
            return Ok(false);
        }
        Ok(self.connection()?.query_row(
            "SELECT EXISTS(SELECT 1 FROM practice_projects p JOIN workspaces w ON w.id=p.workspace_id
             JOIN workspace_access a ON a.workspace_id=w.id
             WHERE w.id=?1 AND w.root=?2 AND p.identity=?3 AND w.identity=?3 AND a.identity=?3
             AND NOT EXISTS(SELECT 1 FROM file_ops f JOIN runs r ON r.id=f.run_id
             JOIN sessions s ON s.id=r.session_id WHERE s.workspace_id=w.id
             AND (f.checked_at IS NULL OR f.phase='needs_review')))",
             params![workspace,root.to_str().ok_or(Error::Unsafe)?,identity],|r|r.get(0))?)
    }

    pub fn ask(
        &self,
        id: &str,
        run: &str,
        call: &str,
        patch: &Patch,
        expires_at: u64,
    ) -> Result<()> {
        self.connection()?.execute(
            "INSERT INTO approvals(id,run_id,call_id,window_id,target_identity,before_hash,after_hash,expires_at,decision)
             VALUES (?,?,?,'main',?,?,?,?,'pending')",
            params![id,run,call,patch.identity,patch.before,patch.after,expires_at])?;
        Ok(())
    }

    // Receipt and intent are one decision. A late or duplicate decision cannot create work.
    pub fn resolve(
        &self,
        id: &str,
        run: &str,
        decision: &str,
        operation: Option<&str>,
    ) -> Result<()> {
        if (decision == "approved") != operation.is_some() {
            return Err(Error::Unsafe);
        }
        let mut db = self.connection()?;
        let tx = db.transaction()?;
        if tx.execute(
            "UPDATE approvals SET decision=?,decided_at=?,operation_id=?
            WHERE id=? AND run_id=? AND decision='pending' AND window_id='main'",
            params![decision, now()?, operation, id, run],
        )? != 1
        {
            return Err(Error::Missing);
        }
        if let Some(op) = operation {
            tx.execute(
                "INSERT INTO file_ops(operation_id,run_id,phase) VALUES(?,?,'intent')",
                params![op, run],
            )?;
        }
        Ok(tx.commit()?)
    }

    pub fn reconcile(&self, operation: &str, outcome: &str) -> Result<String> {
        let at = now()?;
        if self.connection()?.execute(
            "UPDATE file_ops SET phase=?,checked_at=? WHERE operation_id=? AND phase='intent'",
            params![outcome, at, operation],
        )? != 1
        {
            return Err(Error::Missing);
        }
        Ok(at)
    }

    pub fn file_outcome(&self, run: &str) -> Result<Option<String>> {
        let db = self.connection()?;
        let result = db
            .query_row(
                "SELECT phase FROM file_ops WHERE run_id=? ORDER BY rowid DESC LIMIT 1",
                [run],
                |r| r.get::<_, String>(0),
            )
            .optional()?;
        if result.is_some() {
            return Ok(result);
        }
        Ok(db.query_row("SELECT 'unchanged' FROM tool_calls WHERE run_id=? AND name='workspace_patch' LIMIT 1",
            [run],|r|r.get(0)).optional()?)
    }
}
