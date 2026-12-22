//! Per-run queues. Only the supervisor can publish a result, including on cancellation.
use crate::{
    AccessMode, Fault,
    approval::{Closed, Review},
    provider::Launch,
};
use crossbeam_channel::{Receiver, Sender, bounded, never};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::Instant,
};
use xiuer_store::{Index, Tool};
use xiuer_workspace::{Error, Scope, validate};

pub const QUEUE_LIMIT: usize = 32;
const CONCURRENCY: usize = 4;

pub struct Receipt {
    pub id: String,
    pub value: Result<Value, Error>,
}

struct Work {
    id: String,
    list: bool,
    path: String,
}

pub struct Batch {
    pub review: Option<Review>,
    index: Option<Index>,
    waiting: HashMap<String, (Tool, Instant)>,
    queue: Option<Sender<Work>>,
    pub results: Receiver<Receipt>,
    stop: Arc<AtomicBool>,
}

impl Batch {
    pub fn new(config: &Launch, run: &str) -> Result<Self, Fault> {
        let mut batch = Self {
            review: None,
            index: config.archive.as_ref().map(|a| a.index.clone()),
            waiting: HashMap::new(),
            queue: None,
            results: never(),
            stop: Arc::new(AtomicBool::new(false)),
        };
        let Some(a) = config.archive.as_ref() else {
            return Ok(batch);
        };
        if (config.model.provider == "mock" && a.mode == AccessMode::Read)
            || !a
                .index
                .can_read(&a.workspace, &a.identity)
                .map_err(|_| Fault::Storage)?
        {
            return Ok(batch);
        }
        let scope = Arc::new(
            Scope::new(&config.cwd, &a.identity, &a.workspace, run)
                .map_err(|_| Fault::BadRequest)?,
        );
        if a.mode == AccessMode::Confirm {
            if (config.model.provider == "mock"
                && !a
                    .index
                    .practice_grant(&a.workspace, &a.identity, &config.cwd)
                    .map_err(|_| Fault::Storage)?)
                || !a
                    .index
                    .can_propose(&a.workspace, &a.identity, &config.cwd)
                    .map_err(|_| Fault::Storage)?
            {
                return Err(Fault::BadRequest);
            }
            batch.review = Some(Review::new(
                a.index.clone(),
                a.workspace.clone(),
                run,
                scope.clone(),
            ));
        }
        let (tx, rx) = bounded::<Work>(QUEUE_LIMIT);
        let (done, results) = bounded(CONCURRENCY);
        batch.queue = Some(tx);
        batch.results = results;
        for _ in 0..CONCURRENCY {
            let (rx, done, scope, stop) =
                (rx.clone(), done.clone(), scope.clone(), batch.stop.clone());
            thread::Builder::new()
                .name("workspace-read".into())
                .spawn(move || {
                    for work in rx {
                        if stop.load(Ordering::Acquire) {
                            break;
                        }
                        let value = if work.list {
                            scope.list(&work.path, &stop).map(|page| json!(page))
                        } else {
                            scope.read(&work.path).map(|file| json!(file))
                        };
                        if stop.load(Ordering::Acquire)
                            || done.send(Receipt { id: work.id, value }).is_err()
                        {
                            break;
                        }
                    }
                })
                .map_err(|_| Fault::Unavailable)?;
        }
        Ok(batch)
    }

    pub fn request(
        &mut self,
        run: &str,
        body: Value,
    ) -> Result<(Option<Tool>, Option<Receipt>), Fault> {
        let id = body["toolCallId"].as_str().unwrap().to_owned();
        let name = body["name"].as_str().unwrap();
        let list = name == "workspace_list";
        let path = body["args"]["path"].as_str().unwrap();
        let error = if self.stop.load(Ordering::Acquire) {
            Some(Error::Cancelled)
        } else if self.queue.is_none() {
            Some(Error::Denied)
        } else {
            validate(path, list).err()
        };
        let tool = Tool {
            run_id: run.to_owned(),
            tool_call_id: id.clone(),
            name: name.to_owned(),
            path: error.is_none().then(|| path.to_owned()),
            status: "running".into(),
            result_code: None,
            elapsed_ms: None,
            entry_count: None,
            truncated: None,
            decision: None,
            operation_id: None,
            file_outcome: None,
        };
        if let Some(index) = &self.index {
            index
                .start_tool(&tool, &body["args"].to_string())
                .map_err(|_| Fault::Storage)?;
        }
        self.waiting
            .insert(id.clone(), (tool.clone(), Instant::now()));
        if let Some(error) = error {
            return Ok((
                None,
                Some(Receipt {
                    id,
                    value: Err(error),
                }),
            ));
        }
        if name == "workspace_patch" {
            let result = self
                .review
                .as_mut()
                .ok_or(Fault::Protocol)?
                .propose(&id, &body["args"]);
            return match result {
                Ok(()) => Ok((Some(tool), None)),
                Err(error) => Ok((
                    None,
                    Some(Receipt {
                        id,
                        value: Err(error),
                    }),
                )),
            };
        }
        self.queue
            .as_ref()
            .unwrap()
            .try_send(Work {
                id,
                list,
                path: path.into(),
            })
            .map_err(|_| Fault::SlowConsumer)?;
        Ok((Some(tool), None))
    }

    pub fn record(&mut self, closed: &Closed) -> Result<(), Fault> {
        let (tool, _) = self.waiting.get_mut(&closed.call).ok_or(Fault::Protocol)?;
        tool.decision = Some(closed.reason.into());
        tool.operation_id = closed.operation.clone();
        Ok(())
    }
    pub fn finish(&mut self, receipt: Receipt) -> Result<(Option<Tool>, Value), Fault> {
        let (mut tool, started) = self.waiting.remove(&receipt.id).ok_or(Fault::Protocol)?;
        tool.elapsed_ms = Some(started.elapsed().as_millis() as u64);
        let mut body =
            json!({"toolCallId":tool.tool_call_id,"name":tool.name,"ok":receipt.value.is_ok()});
        match receipt.value {
            Ok(value) => {
                tool.status = "completed".into();
                tool.result_code = Some("OK".into());
                tool.entry_count = value["entries"].as_array().map(Vec::len);
                tool.truncated = value["truncated"].as_bool();
                body["result"] = value;
            }
            Err(e) => {
                tool.status = if e == Error::Cancelled {
                    "cancelled"
                } else {
                    "failed"
                }
                .into();
                tool.result_code = Some(e.code().into());
                if tool.decision.is_none() && matches!(e, Error::Denied | Error::InvalidPath) {
                    tool.path = None;
                }
                body["error"] = json!({"code":e.code(),"message":"工作区请求未完成"});
            }
        }
        if let Some(index) = &self.index {
            if tool.operation_id.is_some() {
                tool.file_outcome = index
                    .file_outcome(&tool.run_id)
                    .map_err(|_| Fault::Storage)?;
            }
            index.finish_tool(&tool).map_err(|_| Fault::Storage)?;
            return Ok((Some(tool), body));
        }
        Ok((None, body))
    }

    pub fn cancel(&mut self) -> Vec<Receipt> {
        self.stop.store(true, Ordering::Release);
        self.results = never();
        self.queue = None;
        self.waiting
            .keys()
            .map(|id| Receipt {
                id: id.clone(),
                value: Err(Error::Cancelled),
            })
            .collect()
    }

    pub fn interrupt(&mut self) -> Vec<Tool> {
        self.stop.store(true, Ordering::Release);
        self.waiting
            .drain()
            .map(|(_, (mut t, started))| {
                t.status = "interrupted".into();
                t.result_code = Some("WORKER_LOST".into());
                t.elapsed_ms = Some(started.elapsed().as_millis() as u64);
                if let Some(index) = &self.index {
                    let _ = index.finish_tool(&t);
                }
                t
            })
            .collect()
    }
}
impl Drop for Batch {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::{Archive, QWEN};
    use std::fs;

    #[test]
    fn stop_invalidates_buffered_and_queued_reads_and_rejects_late_calls() {
        let base = std::env::temp_dir().join(format!("xiuer-tools-{}", std::process::id()));
        fs::create_dir(&base).unwrap();
        let private = base.join("data");
        let project = base.join("project");
        fs::create_dir(&private).unwrap();
        fs::create_dir(&project).unwrap();
        fs::write(project.join("file"), "private").unwrap();
        {
            let (cwd, identity) = xiuer_workspace::selection(&project, &private).unwrap();
            let index = Index::open(&private).unwrap();
            let session = "a".repeat(32);
            let workspace = index.remember("w", &cwd, "project").unwrap();
            index.authorize(&workspace, &identity).unwrap();
            index
                .create(&session, &workspace, &session, QWEN.provider, QWEN.model)
                .unwrap();
            index
                .begin(&session, "r", "req", "epoch", "read", 1)
                .unwrap();
            let config = Launch {
                diagnostic: false,
                route: None,
                cwd,
                model: QWEN,
                key: None,
                archive: Some(Archive {
                    mode: AccessMode::Read,
                    path: index.tree(&session).unwrap(),
                    pi_id: session.clone(),
                    workspace,
                    identity,
                    resume: false,
                    inspect: false,
                    index: index.clone(),
                    request: "req".into(),
                    revision: 1,
                }),
            };
            let mut batch = Batch::new(&config, "r").unwrap();
            let request = |i: usize| json!({"toolCallId":format!("t{i}"),"name":"workspace_read","args":{"path":"file"}});
            // Do not consume worker results yet. More calls than the four active workers
            // and four buffered replies force a queue, independent of filesystem speed.
            for i in 0..16 {
                let (card, receipt) = batch.request("r", request(i)).unwrap();
                assert_eq!(card.unwrap().status, "running");
                assert!(receipt.is_none());
            }
            let mut cancelled = batch.cancel();
            assert_eq!(cancelled.len(), 16);
            cancelled.push(batch.request("r", request(16)).unwrap().1.unwrap());
            for r in cancelled {
                let (card, body) = batch.finish(r).unwrap();
                assert_eq!(body["error"]["code"], "CANCELLED");
                assert!(body.get("result").is_none());
                assert_eq!(card.unwrap().status, "cancelled");
            }
            assert!(batch.waiting.is_empty());
            assert!(batch.results.try_recv().is_err());
            let history = index.tools(&session).unwrap();
            assert_eq!(history.len(), 17);
            assert!(history.iter().all(|t| t.status == "cancelled"));
        }
        fs::remove_dir_all(base).unwrap();
    }
}
