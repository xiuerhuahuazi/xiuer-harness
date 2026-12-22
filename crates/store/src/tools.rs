use crate::{Error, Index, Result, digest};
use rusqlite::params;
use serde::Serialize;

/// An audit projection. Never accept worker-supplied output, error text or read tokens.
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Tool {
    pub run_id: String,
    pub tool_call_id: String,
    pub name: String,
    pub path: Option<String>,
    pub status: String,
    pub result_code: Option<String>,
    pub elapsed_ms: Option<u64>,
    pub entry_count: Option<usize>,
    pub truncated: Option<bool>,
    pub decision: Option<String>,
    pub operation_id: Option<String>,
    pub file_outcome: Option<String>,
}

impl Index {
    pub fn authorize(&self, workspace: &str, identity: &str) -> Result<()> {
        let project = self
            .workspaces()?
            .into_iter()
            .find(|p| p.id == workspace)
            .ok_or(Error::Missing)?;
        let (_, current) =
            xiuer_workspace::selection(&project.root, self.root.parent().ok_or(Error::Unsafe)?)
                .map_err(|_| Error::Unsafe)?;
        if current != identity || project.identity != identity {
            return Err(Error::Unsafe);
        }
        self.connection()?.execute(
            "INSERT INTO workspace_access(workspace_id,identity) VALUES (?,?)
             ON CONFLICT(workspace_id) DO UPDATE SET identity=excluded.identity",
            params![workspace, identity],
        )?;
        Ok(())
    }

    pub fn can_read(&self, workspace: &str, identity: &str) -> Result<bool> {
        Ok(self.connection()?.query_row(
            "SELECT EXISTS(SELECT 1 FROM workspace_access WHERE workspace_id=? AND identity=?)",
            params![workspace, identity],
            |r| r.get(0),
        )?)
    }

    pub fn start_tool(&self, t: &Tool, args: &str) -> Result<()> {
        self.connection()?.execute(
            "INSERT INTO tool_calls(run_id,call_id,name,args_digest,relative_path,status)
            VALUES(?,?,?,?,?,'running')",
            params![t.run_id, t.tool_call_id, t.name, digest(args), t.path],
        )?;
        Ok(())
    }

    pub fn finish_tool(&self, t: &Tool) -> Result<()> {
        let db = self.connection()?;
        if db.execute(
            "UPDATE tool_calls SET status=?,result_code=?,elapsed_ms=?,entry_count=?,truncated=?,relative_path=?
             WHERE run_id=? AND call_id=? AND status='running'",
            params![t.status,t.result_code,t.elapsed_ms,t.entry_count,t.truncated,t.path,t.run_id,t.tool_call_id])? != 1 {
            let duplicate:bool=db.query_row(
              "SELECT EXISTS(SELECT 1 FROM tool_calls t LEFT JOIN approvals a ON t.run_id=a.run_id AND t.call_id=a.call_id
               WHERE t.run_id=? AND t.call_id=? AND t.name=? AND t.status=? AND t.result_code IS ?
               AND t.relative_path IS ? AND a.operation_id IS ? AND a.decision IS ?)",
              params![t.run_id,t.tool_call_id,t.name,t.status,t.result_code,t.path,t.operation_id,t.decision],|r|r.get(0))?;
            if !duplicate {return Err(Error::Missing);}
        }
        Ok(())
    }

    pub fn tools(&self, session: &str) -> Result<Vec<Tool>> {
        let db = self.connection()?;
        let mut stmt=db.prepare(
            "SELECT t.run_id,t.call_id,name,relative_path,status,result_code,elapsed_ms,entry_count,truncated,a.decision,a.operation_id,f.phase
            FROM tool_calls t JOIN runs r ON t.run_id=r.id LEFT JOIN approvals a ON a.run_id=t.run_id AND a.call_id=t.call_id LEFT JOIN file_ops f ON f.operation_id=a.operation_id AND f.run_id=t.run_id WHERE r.session_id=? ORDER BY t.rowid")?;
        Ok(stmt
            .query_map([session], |r| {
                Ok(Tool {
                    run_id: r.get(0)?,
                    tool_call_id: r.get(1)?,
                    name: r.get(2)?,
                    path: r.get(3)?,
                    status: r.get(4)?,
                    result_code: r.get(5)?,
                    elapsed_ms: r.get(6)?,
                    entry_count: r.get(7)?,
                    truncated: r.get(8)?,
                    decision: r.get(9)?,
                    operation_id: r.get(10)?,
                    file_outcome: r.get(11)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?)
    }
}
