//! Reconcile before sessions become available. Keep SQLite transactions short:
//! filesystem observations, waiting for native dialogs and writes are outside them.
use super::*;
use serde::Serialize;
use xiuer_workspace::{Evidence, Observation, Scope, selection, stage_name};

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewNotice {
    pub workspace_id: String,
    pub session_id: String,
    pub operation_id: String,
    pub root: String,
    pub path: Option<String>,
    pub reason: String,
    pub checked_at: Option<String>,
}

impl Index {
    pub(crate) fn set_outcome(
        &self,
        operation: &str,
        outcome: &str,
        reason: &str,
    ) -> Result<String> {
        let mut db = self.connection()?;
        let tx = db.transaction()?;
        let at = now()?;
        let changed = tx.execute(
            "UPDATE file_ops SET phase=?1,checked_at=?2
            WHERE operation_id=?3 AND phase='intent' AND checked_at IS NULL
              AND (?1!='verified' OR EXISTS(SELECT 1 FROM file_evidence WHERE operation_id=?3 AND staged_identity IS NOT NULL))",
            params![outcome, at, operation],
        )?;
        if changed == 0 {
            // An identical late receipt is a read, never another write or timestamp.
            return tx.query_row("SELECT checked_at FROM file_ops WHERE operation_id=? AND phase=? AND checked_at IS NOT NULL",
                params![operation,outcome],|r|r.get(0)).optional()?.ok_or(Error::Missing);
        }
        if outcome == "needs_review" {
            tx.execute(
                "INSERT INTO file_reviews(operation_id,reason) VALUES(?,?)",
                params![operation, reason],
            )?;
        }
        tx.commit()?;
        Ok(at)
    }

    pub(crate) fn recover_unfinished(&self) -> Result<()> {
        let pending = {
            let db = self.connection()?;
            let mut q = db.prepare(
                "SELECT operation_id FROM file_ops WHERE phase='intent' AND checked_at IS NULL",
            )?;
            q.query_map([], |r| r.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?
        };
        for op in pending {
            let (outcome, reason) = match self.observe(&op)? {
                Observation::Original => ("original_present", ""),
                Observation::Target => ("target_present", ""),
                Observation::Review(reason) => ("needs_review", reason),
            };
            self.set_outcome(&op, outcome, reason)?;
        }
        // Legacy or unrecognised non-terminal states cannot be silently cleared.
        self.connection()?.execute("UPDATE file_ops SET phase='needs_review'
            WHERE phase!='needs_review' AND operation_id IN (SELECT operation_id FROM unresolved_files)",[])?;
        // If a crash happened after verification but before the tool receipt,
        // preserve the interrupted run and project its known file result.
        self.connection()?.execute(
            "UPDATE tool_calls AS t SET status='completed',result_code='OK'
            WHERE t.status='interrupted' AND t.name='workspace_patch' AND EXISTS(
              SELECT 1 FROM approvals a JOIN file_ops f ON f.operation_id=a.operation_id AND f.run_id=a.run_id
              WHERE a.run_id=t.run_id AND a.call_id=t.call_id AND a.decision='approved'
              AND f.phase='verified' AND f.checked_at IS NOT NULL)",[])?;
        Ok(())
    }

    fn observe(&self, operation: &str) -> Result<Observation> {
        let binding=self.connection()?.query_row(
            "SELECT w.root,w.id,w.identity,r.id,e.relative_path,e.temp_name,e.parent_identity,
                a.target_identity,e.staged_identity,a.before_hash,a.after_hash
             FROM file_ops f JOIN file_evidence e ON f.operation_id=e.operation_id
             JOIN approvals a ON e.approval_id=a.id AND a.operation_id=f.operation_id AND a.run_id=f.run_id
             JOIN tool_calls t ON t.run_id=a.run_id AND t.call_id=a.call_id
             JOIN runs r ON r.id=f.run_id JOIN sessions s ON s.id=r.session_id
             JOIN workspaces w ON w.id=s.workspace_id JOIN workspace_access g ON g.workspace_id=w.id
             WHERE f.operation_id=? AND a.window_id='main' AND a.decision='approved'
               AND t.name='workspace_patch' AND t.relative_path=e.relative_path
               AND w.identity=e.root_identity AND g.identity=w.identity",
               [operation],|r|Ok((PathBuf::from(r.get::<_,String>(0)?),r.get::<_,String>(1)?,
                   r.get::<_,String>(2)?,r.get::<_,String>(3)?,r.get::<_,String>(5)?,
                   Evidence {operation:operation.into(),path:r.get(4)?,parent:r.get(6)?,original:r.get(7)?,
                      staged:r.get(8)?,before:r.get(9)?,after:r.get(10)?}))).optional()?;
        let Some((root, workspace, id, run, temp, evidence)) = binding else {
            return Ok(Observation::Review("INCOMPLETE"));
        };
        if stage_name(operation).ok() != Some(temp)
            || !selection(&root, self.root.parent().ok_or(Error::Unsafe)?)
                .is_ok_and(|(_, identity)| identity == id)
        {
            return Ok(Observation::Review("IDENTITY"));
        }
        Ok(match Scope::new(&root, &id, &workspace, &run) {
            Ok(scope) => scope.observe(&evidence),
            Err(_) => Observation::Review("IDENTITY"),
        })
    }

    pub fn reviews(&self) -> Result<Vec<ReviewNotice>> {
        let db = self.connection()?;
        let mut q=db.prepare(
            "SELECT u.workspace_id,u.session_id,u.operation_id,w.root,coalesce(e.relative_path,t.relative_path),
               coalesce(v.reason,'INCOMPLETE'),u.checked_at FROM unresolved_files u
             JOIN workspaces w ON w.id=u.workspace_id
             LEFT JOIN file_evidence e ON e.operation_id=u.operation_id
             LEFT JOIN file_reviews v ON v.operation_id=u.operation_id
             LEFT JOIN approvals a ON a.operation_id=u.operation_id
             LEFT JOIN tool_calls t ON t.run_id=a.run_id AND t.call_id=a.call_id
             WHERE u.phase='needs_review' ORDER BY u.operation_id")?;
        Ok(q.query_map([], |r| {
            Ok(ReviewNotice {
                workspace_id: r.get(0)?,
                session_id: r.get(1)?,
                operation_id: r.get(2)?,
                root: r.get(3)?,
                path: r.get(4)?,
                reason: r.get(5)?,
                checked_at: r.get(6)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Only the trusted host can supply confirmation after displaying this exact ticket.
    pub fn acknowledge(&self, ticket: &ReviewNotice, confirmed: bool) -> Result<bool> {
        if !confirmed {
            return Ok(false);
        }
        if !self.reviews()?.contains(ticket) {
            return Err(Error::Missing);
        }
        let mut db = self.connection()?;
        let tx = db.transaction()?;
        let at = now()?;
        if tx.execute(
            "UPDATE file_ops SET phase='acknowledged',checked_at=COALESCE(checked_at,?1)
            WHERE operation_id=?2 AND phase='needs_review' AND checked_at IS ?3
            AND NOT EXISTS(SELECT 1 FROM runs WHERE state IN ('starting','running','cancelling'))",
            params![at, ticket.operation_id, ticket.checked_at],
        )? != 1
        {
            return Err(Error::Review);
        }
        tx.execute(
            "INSERT INTO file_reviews(operation_id,reason,acknowledged_at) VALUES(?,?,?)
           ON CONFLICT(operation_id) DO UPDATE SET acknowledged_at=excluded.acknowledged_at",
            params![ticket.operation_id, ticket.reason, at],
        )?;
        tx.commit()?;
        Ok(true)
    }
}
