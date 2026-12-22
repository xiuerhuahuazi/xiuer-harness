//! Only the supervisor mutates these one-run decisions. The adapter and page
//! receive projections, never the mutable patch or a general file-write API.
use crate::{Fault, protocol::id, tools::Receipt};
use crossbeam_channel::{Receiver, bounded, never};
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    sync::Arc,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use xiuer_store::Index;
use xiuer_workspace::{Diff, Error, Patch, Scope};

const LIFETIME: Duration = Duration::from_secs(300);

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Approval {
    pub approval_id: String,
    pub tool_call_id: String,
    pub workspace_id: String,
    pub path: String,
    pub diff: Diff,
    pub expires_at: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileResult {
    pub operation_id: String,
    pub path: String,
    pub file_outcome: String,
    pub checked_at: String,
}

struct Pending {
    view: Approval,
    patch: Arc<Patch>,
    deadline: Instant,
    checking: bool,
}

pub struct Closed {
    pub id: String,
    pub call: String,
    pub reason: &'static str,
    pub operation: Option<String>,
    pub receipt: Option<Receipt>,
}

pub struct Review {
    index: Index,
    workspace: String,
    run: String,
    scope: Arc<Scope>,
    pending: Option<Pending>,
    pub checks: Receiver<Result<(), Error>>,
    declined: HashSet<(String, String, String)>,
    written: bool,
    focused: bool,
}

impl Review {
    pub fn new(index: Index, workspace: String, run: &str, scope: Arc<Scope>) -> Self {
        Self {
            index,
            workspace,
            run: run.into(),
            scope,
            pending: None,
            checks: never(),
            declined: HashSet::new(),
            written: false,
            focused: true,
        }
    }

    pub fn set_focus(&mut self, focused: bool) {
        self.focused = focused;
    }
    pub fn deadline(&self) -> Option<Instant> {
        self.pending.as_ref().map(|p| p.deadline)
    }
    pub fn view(&self) -> Option<Approval> {
        self.pending.as_ref().map(|p| p.view.clone())
    }

    pub fn propose(&mut self, call: &str, args: &Value) -> Result<(), Error> {
        if !self.focused {
            return Err(Error::Denied);
        }
        if self.written {
            return Err(Error::Limit);
        }
        if self.pending.is_some() {
            return Err(Error::Busy);
        }
        let patch = self.scope.propose(
            args["path"].as_str().unwrap(),
            args["readToken"].as_str().unwrap(),
            args["oldText"].as_str().unwrap(),
            args["newText"].as_str().unwrap(),
        )?;
        if self.declined.contains(&(
            patch.path.clone(),
            patch.before.clone(),
            patch.after.clone(),
        )) {
            return Err(Error::Denied);
        }
        let deadline = Instant::now() + LIFETIME;
        let expires_at = (SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| Error::Io)?
            + LIFETIME)
            .as_millis() as u64;
        let view = Approval {
            approval_id: id().map_err(|_| Error::Io)?,
            workspace_id: self.workspace.clone(),
            tool_call_id: call.into(),
            path: patch.path.clone(),
            expires_at,
            diff: patch.diff.clone(),
        };
        self.index
            .ask(&view.approval_id, &self.run, call, &patch, expires_at)
            .map_err(|_| Error::Io)?;
        self.pending = Some(Pending {
            view,
            patch: Arc::new(patch),
            deadline,
            checking: false,
        });
        Ok(())
    }

    pub fn accepts(&self, window: &str, id: &str, now: Instant) -> bool {
        self.focused
            && window == "main"
            && self
                .pending
                .as_ref()
                .is_some_and(|p| p.view.approval_id == id && !p.checking && now < p.deadline)
    }

    // A preflight check runs outside the supervisor. Stop, expiry and leaving
    // the session can still revoke the proposal before an intent exists.
    pub fn check(&mut self) -> Result<(), Fault> {
        let pending = self.pending.as_mut().ok_or(Fault::Protocol)?;
        let (done, checks) = bounded(1);
        let (scope, patch) = (self.scope.clone(), pending.patch.clone());
        std::thread::Builder::new()
            .name("patch-check".into())
            .spawn(move || {
                let _ = done.send(scope.revalidate(&patch));
            })
            .map_err(|_| Fault::Unavailable)?;
        self.checks = checks;
        pending.checking = true;
        Ok(())
    }

    pub fn close(&mut self, reason: &'static str) -> Result<Option<Closed>, Fault> {
        let Some(p) = self.pending.as_ref() else {
            return Ok(None);
        };
        let err = match reason {
            "cancelled" => Error::Cancelled,
            "expired" => Error::Expired,
            "conflict" => Error::Conflict,
            _ => Error::Denied,
        };
        self.index
            .resolve(&p.view.approval_id, &self.run, reason, None)
            .map_err(|_| Fault::Storage)?;
        self.checks = never();
        let p = self.pending.take().unwrap();
        self.declined.insert((
            p.patch.path.clone(),
            p.patch.before.clone(),
            p.patch.after.clone(),
        ));
        Ok(Some(Closed {
            id: p.view.approval_id,
            call: p.view.tool_call_id.clone(),
            reason,
            operation: None,
            receipt: Some(Receipt {
                id: p.view.tool_call_id,
                value: Err(err),
            }),
        }))
    }

    pub fn begin(&mut self) -> Result<(Closed, Commit), Fault> {
        let p = self
            .pending
            .as_ref()
            .filter(|p| p.checking)
            .ok_or(Fault::Protocol)?;
        let operation = id()?;
        self.index
            .resolve(
                &p.view.approval_id,
                &self.run,
                "approved",
                Some((&operation, &p.patch)),
            )
            .map_err(|_| Fault::Storage)?;
        self.checks = never();
        let p = self.pending.take().unwrap();
        let closed = Closed {
            id: p.view.approval_id,
            call: p.view.tool_call_id.clone(),
            reason: "approved",
            operation: Some(operation.clone()),
            receipt: None,
        };
        Ok((
            closed,
            Commit {
                operation,
                call: p.view.tool_call_id,
                scope: self.scope.clone(),
                patch: p.patch,
            },
        ))
    }

    pub fn reconcile(&mut self, commit: Commit) -> Result<(FileResult, Receipt), Fault> {
        let Commit {
            scope,
            patch,
            operation,
            call,
        } = commit;
        let path = patch.path.clone();
        let result = scope.commit(&patch, &operation, |identity| {
            self.index
                .staged(&operation, identity)
                .map_err(|_| Error::Io)
        });
        let outcome = match result {
            Ok(_) => "verified",
            Err(Error::Review) => "needs_review",
            Err(_) => "unchanged",
        };
        self.written = outcome != "unchanged";
        let checked_at = self
            .index
            .reconcile(&operation, outcome)
            .map_err(|_| Fault::Storage)?;
        let value =
            result.map(|sha256| json!({"operationId":operation,"sha256":sha256,"verified":true}));
        Ok((
            FileResult {
                operation_id: operation,
                path,
                file_outcome: outcome.into(),
                checked_at,
            },
            Receipt { id: call, value },
        ))
    }
}

pub struct Commit {
    operation: String,
    call: String,
    scope: Arc<Scope>,
    patch: Arc<Patch>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, path::PathBuf};

    struct Fixture {
        review: Review,
        args: Value,
        _data: Temp,
        root: Temp,
    }
    impl Fixture {
        fn new() -> Self {
            let data = std::env::temp_dir().join(format!("xiuer-decision-{}", id().unwrap()));
            fs::create_dir(&data).unwrap();
            let index = Index::open(&data).unwrap();
            let project = index.practice("w").unwrap();
            let s = id().unwrap();
            index
                .create(&s, "w", &s, "ollama", "qwen3-8b:latest")
                .unwrap();
            index.begin(&s, "r", "req", "epoch", "test", 1).unwrap();
            let scope = Arc::new(Scope::new(&project.root, &project.identity, "w", "r").unwrap());
            let token = scope.read("README.md").unwrap().read_token;
            let args = json!({"path":"README.md","readToken":token,"oldText":"npm start","newText":"npm run dev"});
            index
                .start_tool(
                    &xiuer_store::Tool {
                        run_id: "r".into(),
                        tool_call_id: "one".into(),
                        name: "workspace_patch".into(),
                        path: Some("README.md".into()),
                        status: "running".into(),
                        result_code: None,
                        elapsed_ms: None,
                        entry_count: None,
                        truncated: None,
                        decision: None,
                        operation_id: None,
                        file_outcome: None,
                    },
                    &args.to_string(),
                )
                .unwrap();
            let review = Review::new(index, "w".into(), "r", scope);
            Self {
                review,
                args,
                _data: Temp(data),
                root: Temp(project.root),
            }
        }
        fn text(&self) -> String {
            fs::read_to_string(self.root.0.join("README.md")).unwrap()
        }
    }
    struct Temp(PathBuf);
    impl Drop for Temp {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).unwrap();
        }
    }

    #[test]
    fn a15_deadline_is_exclusive_and_a_closed_diff_cannot_be_requested_again() {
        for reason in ["expired", "rejected", "superseded"] {
            let mut f = Fixture::new();
            let r = &mut f.review;
            let start = Instant::now();
            r.propose("one", &f.args).unwrap();
            let item = r.view().unwrap();
            let end = r.deadline().unwrap();
            assert!(end >= start + Duration::from_secs(300));
            assert!(r.accepts("main", &item.approval_id, end - Duration::from_nanos(1)));
            assert!(!r.accepts("main", &item.approval_id, end));
            assert!(!r.accepts("other", &item.approval_id, start));
            assert!(!r.accepts("main", "stale", start));
            let closed = r.close(reason).unwrap().unwrap();
            assert_eq!(
                closed.receipt.unwrap().value.unwrap_err(),
                if reason == "expired" {
                    Error::Expired
                } else {
                    Error::Denied
                }
            );
            assert!(!r.accepts("main", &item.approval_id, start));
            assert_eq!(r.propose("two", &f.args), Err(Error::Denied));
            assert!(r.view().is_none());
            assert_eq!(f.text(), "## 启动\nnpm start\n");
        }
    }

    #[test]
    fn a16_stop_before_intent_discards_even_a_completed_preflight() {
        let mut f = Fixture::new();
        let r = &mut f.review;
        r.propose("one", &f.args).unwrap();
        let id = r.view().unwrap().approval_id;
        r.check().unwrap();
        let result = r.checks.clone();
        let closed = r.close("cancelled").unwrap().unwrap();
        assert_eq!(closed.receipt.unwrap().value, Err(Error::Cancelled));
        assert_eq!(result.recv_timeout(Duration::from_secs(5)).unwrap(), Ok(()));
        assert!(!r.accepts("main", &id, Instant::now()));
        assert!(r.begin().is_err());
        assert_eq!(
            r.index.file_outcome("r").unwrap().as_deref(),
            Some("unchanged")
        );
        assert_eq!(f.text(), "## 启动\nnpm start\n");
    }

    #[test]
    fn a16_a17_once_an_intent_exists_reconcile_it_once_even_after_stop() {
        let mut f = Fixture::new();
        let r = &mut f.review;
        r.propose("one", &f.args).unwrap();
        let id = r.view().unwrap().approval_id;
        assert_eq!(r.propose("concurrent", &f.args), Err(Error::Busy));
        r.check().unwrap();
        assert!(!r.accepts("main", &id, Instant::now()));
        assert_eq!(
            r.checks.recv_timeout(Duration::from_secs(5)).unwrap(),
            Ok(())
        );
        let (closed, commit) = r.begin().unwrap();
        assert_eq!(
            r.index.file_outcome("r").unwrap().as_deref(),
            Some("intent")
        );
        assert!(r.close("cancelled").unwrap().is_none());
        let (outcome, receipt) = r.reconcile(commit).unwrap();
        assert_eq!(Some(outcome.operation_id), closed.operation);
        assert_eq!(outcome.file_outcome, "verified");
        assert_eq!(receipt.value.unwrap()["verified"], true);
        assert_eq!(
            r.index.file_outcome("r").unwrap().as_deref(),
            Some("verified")
        );
        assert!(r.begin().is_err());
        assert_eq!(r.propose("next", &f.args), Err(Error::Limit));
        assert_eq!(f.text(), "## 启动\nnpm run dev\n");
    }
}
