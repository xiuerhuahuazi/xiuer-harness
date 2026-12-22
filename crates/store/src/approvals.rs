use crate::{Error, Index, Result, Workspace, now};
use rusqlite::{OptionalExtension, params};
use xiuer_workspace::{Patch, create_practice, is_practice, selection, stage_name};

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
        let private = self.root.parent().ok_or(Error::Unsafe)?;
        if !selection(root, private).is_ok_and(|(_, id)| id == identity) {
            return Ok(false);
        }
        Ok(self.connection()?.query_row(
            "SELECT EXISTS(SELECT 1 FROM workspaces w JOIN workspace_access a ON a.workspace_id=w.id
             WHERE w.id=?1 AND w.root=?2 AND w.identity=?3 AND a.identity=?3
             AND NOT EXISTS(SELECT 1 FROM unresolved_files WHERE workspace_id=w.id))",
             params![workspace,root.to_str().ok_or(Error::Unsafe)?,identity],|r|r.get(0))?)
    }

    pub fn practice_grant(
        &self,
        workspace: &str,
        identity: &str,
        root: &std::path::Path,
    ) -> Result<bool> {
        Ok(is_practice(root) && self.connection()?.query_row(
            "SELECT EXISTS(SELECT 1 FROM practice_projects WHERE workspace_id=? AND identity=?)",
            params![workspace,identity],|r|r.get(0))?)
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
        operation: Option<(&str, &Patch)>,
    ) -> Result<()> {
        if (decision == "approved") != operation.is_some() {
            return Err(Error::Unsafe);
        }
        let mut db = self.connection()?;
        let tx = db.transaction()?;
        if tx.execute(
            "UPDATE approvals SET decision=?,decided_at=?,operation_id=?
            WHERE id=? AND run_id=? AND decision='pending' AND window_id='main'",
            params![decision, now()?, operation.map(|o| o.0), id, run],
        )? != 1
        {
            return Err(Error::Missing);
        }
        if let Some((op, patch)) = operation {
            let temp = stage_name(op).map_err(|_| Error::Unsafe)?;
            tx.execute(
                "INSERT INTO file_ops(operation_id,run_id,phase) VALUES(?,?,'intent')",
                params![op, run],
            )?;
            if tx.execute(
              "INSERT INTO file_evidence(operation_id,approval_id,root_identity,parent_identity,relative_path,temp_name)
               SELECT a.operation_id,a.id,w.identity,?1,?2,?3 FROM approvals a
               JOIN runs r ON r.id=a.run_id JOIN sessions s ON s.id=r.session_id
               JOIN workspaces w ON w.id=s.workspace_id
               JOIN workspace_access g ON g.workspace_id=w.id AND g.identity=w.identity
               JOIN tool_calls t ON t.run_id=r.id AND t.call_id=a.call_id
               WHERE a.id=?4 AND a.target_identity=?5 AND a.before_hash=?6 AND a.after_hash=?7
                 AND t.name='workspace_patch' AND t.status='running' AND t.relative_path=?2
                 AND r.state IN ('starting','running') AND r.stop_requested=0
                 AND NOT EXISTS(SELECT 1 FROM unresolved_files u WHERE u.workspace_id=w.id AND u.operation_id!=a.operation_id)
                 AND NOT EXISTS(SELECT 1 FROM file_ops f WHERE f.run_id=r.id AND f.phase='verified')",
               params![patch.parent_identity,patch.path,temp,id,patch.identity,patch.before,patch.after])? != 1 {
                return Err(Error::Unsafe);
            }
        }
        Ok(tx.commit()?)
    }

    pub fn staged(&self, operation: &str, identity: &str) -> Result<()> {
        if self.connection()?.execute(
            "UPDATE file_evidence SET staged_identity=?1 WHERE operation_id=?2 AND staged_identity IS NULL
               AND EXISTS(SELECT 1 FROM file_ops WHERE operation_id=?2 AND phase='intent')",
               params![identity,operation])? != 1 {return Err(Error::Missing);}
        Ok(())
    }

    pub fn reconcile(&self, operation: &str, outcome: &str) -> Result<String> {
        if !matches!(outcome, "verified" | "unchanged" | "needs_review") {
            return Err(Error::Unsafe);
        }
        self.set_outcome(operation, outcome, "CHECK_FAILED")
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
