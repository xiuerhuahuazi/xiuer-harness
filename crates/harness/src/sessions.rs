//! Live projections and durable session ownership. Restoring a view never starts a run.
use crate::network::{Attempt, Diagnostics, Network, Problem, Route};
use crate::provider::Archive;
use crate::{
    AccessMode, Approval, Event, Fault, FileResult, Outcome, Runtime,
    protocol::id,
    provider::{self, Launch, MOCK, Model},
};
use serde::Serialize;
use std::{
    collections::{HashMap, HashSet, VecDeque},
    path::PathBuf,
    sync::{Arc, Mutex},
    thread,
};
pub use xiuer_store::{Index, ReviewNotice, Tool, Workspace};

const HISTORY: usize = 128;
type Sink = Box<dyn Fn(Change) -> bool + Send>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    BadRequest,
    Busy,
    Consent,
    Proxy(Problem),
    Credentials,
    History,
    Review,
    Workspace,
    Database,
    Model,
    Storage,
    Resync,
    StaleApproval,
    Unavailable,
}

impl From<xiuer_store::Error> for Error {
    fn from(e: xiuer_store::Error) -> Self {
        if e == xiuer_store::Error::Review {
            Self::Review
        } else {
            Self::Database
        }
    }
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RunState {
    pub run_id: String,
    pub state: &'static str,
    pub stop_requested: bool,
    pub reason: Option<&'static str>,
    pub attempt: Option<u64>,
}

impl RunState {
    fn recovered(run: xiuer_store::Run, selection: Model) -> Self {
        let (state, reason) = match run.state.as_str() {
            "completed" => ("completed", None),
            "cancelled" => ("cancelled", Some("任务已停止。")),
            "failed" => (
                "failed",
                Some(provider::failure_message(
                    selection,
                    run.error.as_deref().unwrap_or_default(),
                )),
            ),
            _ => (
                "interrupted",
                Some("上次任务已中断。仅恢复已完成的历史，未重新发送。"),
            ),
        };
        Self {
            run_id: run.id,
            state,
            reason,
            stop_requested: run.stopped,
            attempt: None,
        }
    }
    pub fn active(&self) -> bool {
        matches!(
            self.state,
            "starting" | "running" | "awaiting_approval" | "committing" | "cancelling"
        )
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Message {
    pub message_id: String,
    pub run_id: String,
    pub role: &'static str,
    pub text: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub session_id: String,
    pub workspace_id: String,
    #[serde(flatten)]
    pub selection: Model,
    pub title: String,
    pub revision: u64,
    pub run: Option<RunState>,
    pub messages: Vec<Message>,
    pub tools: Vec<Tool>,
    pub mode: AccessMode,
    pub pending_approval: Option<Approval>,
    pub file_outcome: Option<String>,
    pub history_truncated: bool,
    pub history_error: bool,
    pub workspace_available: bool,
    pub updated_at: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Change {
    pub session_id: String,
    pub run_id: String,
    pub revision: u64,
    #[serde(flatten)]
    pub update: Update,
}

#[derive(Clone, Debug, Serialize)]
#[serde(tag = "type", content = "data", rename_all_fields = "camelCase")]
pub enum Update {
    #[serde(rename = "run.changed")]
    Run {
        #[serde(flatten)]
        run: RunState,
        title: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        user: Option<Message>,
    },
    #[serde(rename = "approval.requested")]
    Approval(Box<Approval>),
    #[serde(rename = "approval.closed")]
    Closed {
        approval_id: String,
        reason: &'static str,
    },
    #[serde(rename = "file.reconciled")]
    File(FileResult),
    #[serde(rename = "tool.changed")]
    Tool(Tool),
    #[serde(rename = "text.delta")]
    Delta { message_id: String, delta: String },
    #[serde(rename = "message.final")]
    Final { message_id: String, text: String },
}

struct Durable {
    index: Index,
    pi_id: String,
    identity: String,
    has_history: bool,
    unread: bool,
}

pub struct ClearTicket {
    id: String,
    revision: u64,
}

struct Session {
    attempt: Option<Attempt>,
    durable: Option<Durable>,
    snapshot: Snapshot,
    cwd: PathBuf,
    // Map an accepted client request to its original user message and last known state.
    requests: HashMap<String, (usize, RunState)>,
    history: VecDeque<Change>,
    listener: Option<Sink>,
}

impl Session {
    fn archive(&self, request: Option<&str>) -> Result<Option<Archive>, Error> {
        let Some(d) = &self.durable else {
            return Ok(None);
        };
        let path = d
            .index
            .tree(&self.snapshot.session_id)
            .map_err(|_| Error::History)?;
        let resume = path.try_exists().map_err(|_| Error::History)?;
        if !resume && d.has_history {
            return Err(Error::History);
        }
        Ok(Some(Archive {
            mode: if request.is_none() {
                AccessMode::Read
            } else {
                self.snapshot.mode
            },
            path,
            pi_id: d.pi_id.clone(),
            workspace: self.snapshot.workspace_id.clone(),
            identity: d.identity.clone(),
            resume,
            inspect: request.is_none(),
            index: d.index.clone(),
            request: request.unwrap_or_default().to_owned(),
            revision: self.snapshot.revision + 1,
        }))
    }

    fn workspace_available(&self) -> bool {
        self.durable
            .as_ref()
            .is_none_or(|d| xiuer_store::identity(&self.cwd).is_ok_and(|id| id == d.identity))
    }
    fn active(&self) -> bool {
        self.snapshot.run.as_ref().is_some_and(RunState::active)
    }

    fn publish(&mut self, update: Update) {
        let view = &mut self.snapshot;
        view.revision += 1;
        let event = Change {
            revision: view.revision,
            session_id: view.session_id.clone(),
            run_id: view.run.as_ref().unwrap().run_id.clone(),
            update,
        };
        if self.history.len() == HISTORY {
            self.history.pop_front();
        }
        self.history.push_back(event.clone());
        if self.listener.as_ref().is_some_and(|send| !send(event)) {
            self.listener = None;
        }
    }

    fn changed(&mut self, user: Option<Message>) {
        self.publish(Update::Run {
            run: self.snapshot.run.clone().unwrap(),
            title: self.snapshot.title.clone(),
            user,
        });
    }

    fn record_text(&mut self, message_id: String, text: String, complete: bool) {
        self.snapshot.run.as_mut().unwrap().attempt = None;
        let run_id = &self.snapshot.run.as_ref().unwrap().run_id;
        let messages = &mut self.snapshot.messages;
        let found = messages
            .iter_mut()
            .rev()
            .find(|m| m.role == "assistant" && &m.run_id == run_id && m.message_id == message_id);
        if let Some(message) = found {
            if complete {
                message.text.clone_from(&text);
            } else {
                message.text.push_str(&text);
            }
        } else {
            messages.push(Message {
                role: "assistant",
                run_id: run_id.clone(),
                message_id: message_id.clone(),
                text: text.clone(),
            });
        }
        self.publish(if complete {
            Update::Final { message_id, text }
        } else {
            Update::Delta {
                message_id,
                delta: text,
            }
        });
    }

    fn apply(&mut self, run_id: &str, event: Event) {
        let Some(run) = self.snapshot.run.as_mut() else {
            return;
        };
        if run.run_id != run_id
            || !run.active()
            || (run.stop_requested
                && !matches!(
                    event,
                    Event::Finished(_)
                        | Event::Tool(_)
                        | Event::ApprovalClosed { .. }
                        | Event::Reconciled(_)
                ))
        {
            return;
        }
        if let Some(attempt) = self.attempt.as_mut() {
            attempt.observe(self.snapshot.selection, &event);
        }
        let mut code = None;
        match event {
            Event::Approval(view) => {
                run.state = "awaiting_approval";
                self.snapshot.pending_approval = Some((*view).clone());
                self.publish(Update::Approval(view));
                return;
            }
            Event::ApprovalClosed { id, reason } => {
                self.snapshot.pending_approval = None;
                if !run.stop_requested {
                    run.state = if reason == "approved" {
                        "committing"
                    } else {
                        "running"
                    };
                }
                self.publish(Update::Closed {
                    approval_id: id,
                    reason,
                });
                return;
            }
            Event::Reconciled(file) => {
                if !run.stop_requested {
                    run.state = "running";
                }
                if file.file_outcome == "needs_review" {
                    self.snapshot.mode = AccessMode::Read;
                }
                self.snapshot.file_outcome = Some(file.file_outcome.clone());
                self.publish(Update::File(file));
                return;
            }
            Event::Tool(tool) => {
                let tool = *tool;
                if tool.name == "workspace_patch" && self.snapshot.file_outcome.is_none() {
                    self.snapshot.file_outcome = Some("unchanged".into());
                }
                if let Some(previous) = self
                    .snapshot
                    .tools
                    .iter_mut()
                    .find(|t| t.run_id == run_id && t.tool_call_id == tool.tool_call_id)
                {
                    *previous = tool.clone();
                } else {
                    self.snapshot.tools.push(tool.clone());
                }
                self.publish(Update::Tool(tool));
                return;
            }
            Event::Started => run.state = "running",
            Event::Retrying { attempt, .. } => run.attempt = Some(attempt),
            Event::Delta { message_id, text } => return self.record_text(message_id, text, false),
            Event::Final { message_id, text } => return self.record_text(message_id, text, true),
            Event::Cancelling => {
                run.stop_requested = true;
                run.state = "cancelling";
            }
            Event::Finished(outcome) => {
                self.snapshot.pending_approval = None;
                if run.state == "committing" {
                    self.snapshot.mode = AccessMode::Read;
                    self.snapshot.file_outcome = Some("needs_review".into());
                }
                // The supervisor reserves a terminal slot even if the consumer was stalled.
                for tool in &mut self.snapshot.tools {
                    if tool.run_id == run_id && tool.status == "running" {
                        let cancelled = matches!(outcome, Outcome::Cancelled);
                        tool.status = if cancelled {
                            "cancelled"
                        } else {
                            "interrupted"
                        }
                        .into();
                        tool.result_code = Some(
                            if cancelled {
                                "CANCELLED"
                            } else {
                                "WORKER_LOST"
                            }
                            .into(),
                        );
                    }
                }
                run.attempt = None;
                (run.state, run.reason) = match outcome {
                    Outcome::Completed | Outcome::Handled => ("completed", None),
                    Outcome::Cancelled => ("cancelled", Some("任务已停止。")),
                    Outcome::Failed(failure) => {
                        let reason = provider::failure_message(self.snapshot.selection, &failure);
                        code = Some(failure);
                        ("failed", Some(reason))
                    }
                    Outcome::Interrupted(fault) => (
                        "interrupted",
                        Some(match fault {
                            Fault::Timeout => "适配器响应超时，任务已中断。",
                            Fault::WorkerLost => "适配器已断开，任务已中断。",
                            Fault::ToolsetMismatch => provider::failure_message(
                                self.snapshot.selection,
                                "TOOLSET_MISMATCH",
                            ),
                            Fault::SlowConsumer => "接收进度超时，任务已中断。",
                            _ => "适配器返回了异常消息，任务已中断。",
                        }),
                    ),
                };
            }
        }
        if let Some(d) = &mut self.durable {
            if run.state == "completed" {
                d.has_history = true;
            }
            match d.index.update(
                &self.snapshot.session_id,
                run_id,
                match run.state {
                    "awaiting_approval" | "committing" => "running",
                    other => other,
                },
                run.stop_requested,
                code.as_deref(),
                self.snapshot.revision + 1,
            ) {
                Ok(at) => self.snapshot.updated_at = Some(at),
                Err(_) => {
                    self.snapshot.history_error = true;
                    if !run.active() {
                        run.state = "interrupted";
                        run.reason = Some("无法保存本机会话状态，请检查磁盘空间和访问权限。");
                    }
                }
            }
        }
        self.changed(None);
    }
}

#[derive(Default)]
struct Store {
    network: Network,
    index: Option<Index>,
    sessions: Vec<Session>,
    // One online provider and one disclosure version in this process.
    openai_consent: HashSet<String>,
    changing_credentials: bool,
    probe: Option<Probe>,
}

struct Probe {
    session: String,
    worker: String,
}

impl Store {
    fn busy(&self) -> bool {
        self.probe.is_some()
            || self.changing_credentials
            || self.sessions.iter().any(Session::active)
    }

    fn session(&mut self, id: &str) -> Result<&mut Session, Error> {
        self.sessions
            .iter_mut()
            .find(|s| s.snapshot.session_id == id)
            .ok_or(Error::BadRequest)
    }
}

#[derive(Default, Clone)]
pub struct Sessions(Arc<Mutex<Store>>);

pub struct CredentialChange(Arc<Mutex<Store>>);

impl CredentialChange {
    pub fn changed(&self) {
        self.0.lock().unwrap().openai_consent.clear();
    }
}

impl Drop for CredentialChange {
    fn drop(&mut self) {
        self.0.lock().unwrap().changing_credentials = false;
    }
}

impl Sessions {
    /// Attach the native reader before exposing the new sessions to the desktop.
    pub fn with_system_proxy(
        self,
        reader: impl Fn() -> Result<Route, Problem> + Send + Sync + 'static,
    ) -> Self {
        self.0.lock().unwrap().network = Network::new(reader);
        self
    }

    pub fn diagnostics(&self, session: Option<&str>) -> Result<Diagnostics, Error> {
        let mut store = self.0.lock().unwrap();
        let (model, last) = if let Some(id) = session {
            let s = store.session(id)?;
            (Some(s.snapshot.selection), s.attempt)
        } else {
            (None, None)
        };
        Ok(store.network.report(
            model,
            last,
            store
                .probe
                .as_ref()
                .is_some_and(|p| Some(p.session.as_str()) == session),
        ))
    }

    pub fn check_network(
        &self,
        runtime: &Runtime,
        session: &str,
        model: Model,
        credential: impl FnOnce() -> Result<String, Error>,
    ) -> Result<(), Error> {
        use std::time::{Duration, Instant};
        let (run, worker, mut attempt) = {
            let mut store = self.0.lock().unwrap();
            if store.busy() {
                return Err(Error::Busy);
            }
            let s = store.session(session)?;
            if s.snapshot.selection != model || model.provider == "mock" {
                return Err(Error::Model);
            }
            let workspace = s.snapshot.workspace_id.clone();
            if model.online() && !store.openai_consent.contains(&workspace) {
                return Err(Error::Consent);
            }
            let route = store.network.resolve(model).map_err(Error::Proxy)?;
            let key = if model.online() {
                let value = credential()?;
                if value.is_empty() {
                    return Err(Error::Credentials);
                }
                Some(value)
            } else {
                None
            };
            let worker = id().map_err(|_| Error::Unavailable)?;
            let mut attempt = Attempt::started(&route);
            attempt.diagnostic = true;
            let run = runtime
                .probe(worker.clone(), model, route, key)
                .map_err(|_| Error::Unavailable)?;
            store.probe = Some(Probe {
                session: session.into(),
                worker: worker.clone(),
            });
            store.session(session)?.attempt = Some(attempt);
            (run, worker, attempt)
        };
        // Drain text without projecting it. A hung provider cannot retain a probe worker.
        let deadline = Instant::now() + Duration::from_secs(90);
        loop {
            let event = run.events.recv_deadline(deadline).unwrap_or_else(|error| {
                Event::Finished(Outcome::Interrupted(if error.is_timeout() {
                    Fault::Timeout
                } else {
                    Fault::WorkerLost
                }))
            });
            attempt.observe(model, &event);
            if matches!(event, Event::Finished(_)) {
                break;
            }
        }
        let retired = runtime.invalidate(vec![worker]);
        let mut store = self.0.lock().unwrap();
        store.probe = None;
        store.session(session)?.attempt = Some(attempt);
        retired.map_err(|_| Error::Unavailable)
    }

    pub fn cancel_check(&self, runtime: &Runtime, session: Option<&str>) -> Result<(), Error> {
        let store = self.0.lock().unwrap();
        if let Some(probe) = &store.probe
            && session.is_none_or(|id| id == probe.session)
        {
            runtime
                .invalidate(vec![probe.worker.clone()])
                .map_err(|_| Error::Unavailable)?;
        }
        Ok(())
    }

    pub fn set_proxy(&self, address: Option<&str>) -> Result<(), Error> {
        let mut store = self.0.lock().unwrap();
        if store.busy() {
            return Err(Error::Busy);
        }
        store.network.update(address).map_err(Error::Proxy)
    }

    pub fn restore(index: Index) -> Result<Self, Error> {
        let workspaces = index.workspaces()?;
        let mut sessions = vec![];
        for row in index.sessions()? {
            let project = workspaces
                .iter()
                .find(|w| w.id == row.workspace_id)
                .ok_or(Error::Database)?;
            // An unsupported provider must not prevent opening the remaining histories.
            // Keep its index and tree intact for a compatible build.
            let Ok(selection) = Model::stored(&row.provider, &row.model) else {
                continue;
            };
            let run = index
                .latest(&row.id)?
                .map(|r| RunState::recovered(r, selection));
            let snapshot = Snapshot {
                mode: AccessMode::Read,
                pending_approval: None,
                file_outcome: run
                    .as_ref()
                    .map(|r| index.file_outcome(&r.run_id))
                    .transpose()?
                    .flatten(),
                tools: index.tools(&row.id)?,
                session_id: row.id,
                workspace_id: row.workspace_id,
                selection,
                revision: row.revision,
                title: "新会话".into(),
                run,
                messages: vec![],
                history_truncated: false,
                history_error: false,
                workspace_available: xiuer_store::identity(&project.root)
                    .is_ok_and(|id| id == project.identity),
                updated_at: Some(row.updated_at),
            };
            sessions.push(Session {
                snapshot,
                cwd: project.root.clone(),
                durable: Some(Durable {
                    index: index.clone(),
                    pi_id: row.pi_id,
                    identity: project.identity.clone(),
                    has_history: row.has_history,
                    unread: true,
                }),
                requests: HashMap::new(),
                history: VecDeque::new(),
                listener: None,
                attempt: None,
            });
        }
        Ok(Self(Arc::new(Mutex::new(Store {
            index: Some(index),
            sessions,
            ..Store::default()
        }))))
    }

    pub fn read(&self, runtime: &Runtime, session: &str) -> Result<Snapshot, Error> {
        let (config, revision) = {
            let mut store = self.0.lock().unwrap();
            let s = store.session(session)?;
            s.snapshot.workspace_available = s.workspace_available();
            if !s.durable.as_ref().is_some_and(|d| d.unread) {
                return Ok(s.snapshot.clone());
            }
            let archive = match s.archive(None) {
                Ok(Some(a)) if a.resume => a,
                result => {
                    s.snapshot.history_error = result.is_err();
                    if let Some(d) = &mut s.durable {
                        d.unread = false;
                    }
                    return Ok(s.snapshot.clone());
                }
            };
            (
                Launch {
                    diagnostic: false,
                    model: s.snapshot.selection,
                    cwd: s.cwd.clone(),
                    key: None,
                    route: None,
                    archive: Some(archive),
                },
                s.snapshot.revision,
            )
        };
        let history = runtime.inspect(session, &config);
        let mut store = self.0.lock().unwrap();
        let s = store.session(session)?;
        if s.snapshot.revision != revision || !s.durable.as_ref().is_some_and(|d| d.unread) {
            return Ok(s.snapshot.clone());
        }
        if let Some(d) = &mut s.durable {
            d.unread = false;
        }
        match history {
            Ok((messages, truncated)) => {
                if let Some(first) = messages.iter().find(|m| m.role == "user") {
                    s.snapshot.title = first
                        .text
                        .trim()
                        .lines()
                        .next()
                        .unwrap_or("新会话")
                        .chars()
                        .take(32)
                        .collect();
                }
                s.snapshot.messages = messages;
                s.snapshot.history_truncated = truncated;
            }
            Err(_) => s.snapshot.history_error = true,
        }
        Ok(s.snapshot.clone())
    }

    pub fn prepare_clear(&self, session: &str) -> Result<ClearTicket, Error> {
        let mut store = self.0.lock().unwrap();
        if store.busy() {
            return Err(Error::Busy);
        }
        let s = store.session(session)?;
        let d = s.durable.as_ref().ok_or(Error::BadRequest)?;
        d.index.can_clear(session)?;
        Ok(ClearTicket {
            id: session.to_owned(),
            revision: s.snapshot.revision,
        })
    }

    pub fn clear(
        &self,
        runtime: &Runtime,
        ticket: ClearTicket,
        confirmed: bool,
    ) -> Result<bool, Error> {
        if !confirmed {
            return Ok(false);
        }
        let mut store = self.0.lock().unwrap();
        if store.busy() {
            return Err(Error::Busy);
        }
        let s = store.session(&ticket.id)?;
        if s.snapshot.revision != ticket.revision {
            return Err(Error::Resync);
        }
        let d = s.durable.as_ref().ok_or(Error::BadRequest)?;
        d.index.can_clear(&ticket.id)?;
        runtime
            .invalidate(vec![ticket.id.clone()])
            .map_err(|_| Error::Unavailable)?;
        d.index.clear(&ticket.id)?;
        store
            .sessions
            .retain(|s| s.snapshot.session_id != ticket.id);
        Ok(true)
    }

    pub fn open(&self, workspace_id: &str) -> Result<Snapshot, Error> {
        self.open_model(workspace_id, PathBuf::new(), MOCK)
    }

    pub fn open_model(
        &self,
        workspace_id: &str,
        cwd: PathBuf,
        model: Model,
    ) -> Result<Snapshot, Error> {
        let selection = Model::resolve(model.provider, model.model)?;
        let mut store = self.0.lock().unwrap();
        let mut snapshot = Snapshot {
            session_id: id().map_err(|_| Error::Unavailable)?,
            workspace_id: workspace_id.to_owned(),
            selection,
            title: "新会话".into(),
            revision: 0,
            run: None,
            tools: vec![],
            mode: AccessMode::Read,
            pending_approval: None,
            file_outcome: None,
            messages: vec![],
            history_truncated: false,
            history_error: false,
            workspace_available: true,
            updated_at: None,
        };
        let durable =
            if let Some(index) = store.index.as_ref().filter(|_| !cwd.as_os_str().is_empty()) {
                let workspace = index
                    .workspaces()?
                    .into_iter()
                    .find(|w| w.id == workspace_id && w.root == cwd)
                    .ok_or(Error::Workspace)?;
                if xiuer_store::identity(&cwd).ok() != Some(workspace.identity.clone()) {
                    return Err(Error::Workspace);
                }
                let pi_id = id().map_err(|_| Error::Unavailable)?;
                snapshot.updated_at = Some(index.create(
                    &snapshot.session_id,
                    workspace_id,
                    &pi_id,
                    selection.provider,
                    selection.model,
                )?);
                Some(Durable {
                    index: index.clone(),
                    pi_id,
                    identity: workspace.identity,
                    has_history: false,
                    unread: false,
                })
            } else {
                None
            };
        store.sessions.insert(
            0,
            Session {
                snapshot: snapshot.clone(),
                durable,
                cwd,
                requests: HashMap::new(),
                history: VecDeque::new(),
                listener: None,
                attempt: None,
            },
        );
        Ok(snapshot)
    }

    pub fn configure(
        &self,
        runtime: &Runtime,
        session: &str,
        mode: &str,
        model: &str,
    ) -> Result<Snapshot, Error> {
        let mut store = self.0.lock().unwrap();
        let mode = match mode {
            "read" => AccessMode::Read,
            "confirm" => AccessMode::Confirm,
            _ => return Err(Error::BadRequest),
        };
        if store.busy() {
            return Err(Error::Busy);
        }
        let s = store.session(session)?;
        let selection = Model::resolve(s.snapshot.selection.provider, model)?;
        if mode == AccessMode::Confirm {
            let d = s.durable.as_ref().ok_or(Error::BadRequest)?;
            if selection == MOCK
                || (selection.provider == "mock"
                    && !d
                        .index
                        .practice_grant(&s.snapshot.workspace_id, &d.identity, &s.cwd)?)
                || !d
                    .index
                    .can_propose(&s.snapshot.workspace_id, &d.identity, &s.cwd)?
            {
                return Err(Error::BadRequest);
            }
        }
        if selection != s.snapshot.selection || mode != s.snapshot.mode {
            runtime
                .invalidate(vec![session.to_owned()])
                .map_err(|_| Error::Unavailable)?;
            if let Some(d) = &s.durable {
                s.snapshot.updated_at = Some(d.index.configure(
                    session,
                    selection.model,
                    s.snapshot.revision + 1,
                )?);
            }
            s.snapshot.mode = mode;
            if selection != s.snapshot.selection {
                s.attempt = None;
            }
            s.snapshot.selection = selection;
            s.snapshot.revision += 1;
            s.history.clear();
            s.listener = None;
        }
        Ok(s.snapshot.clone())
    }

    pub fn acknowledge(
        &self,
        runtime: &Runtime,
        ticket: &ReviewNotice,
        confirmed: bool,
    ) -> Result<bool, Error> {
        if !confirmed {
            return Ok(false);
        }
        let mut store = self.0.lock().unwrap();
        if store.busy() {
            return Err(Error::Busy);
        }
        let index = store.index.clone().ok_or(Error::Database)?;
        let affected = store
            .sessions
            .iter()
            .filter(|s| s.snapshot.workspace_id == ticket.workspace_id)
            .map(|s| s.snapshot.session_id.clone())
            .collect();
        runtime
            .invalidate(affected)
            .map_err(|_| Error::Unavailable)?;
        index.acknowledge(ticket, true)?;
        for s in store
            .sessions
            .iter_mut()
            .filter(|s| s.snapshot.workspace_id == ticket.workspace_id)
        {
            let view = &mut s.snapshot;
            view.mode = AccessMode::Read;
            view.tools = index.tools(&view.session_id)?;
            view.file_outcome = view
                .run
                .as_ref()
                .map(|r| index.file_outcome(&r.run_id))
                .transpose()?
                .flatten();
            view.updated_at =
                Some(index.configure(&view.session_id, view.selection.model, view.revision + 1)?);
            view.revision += 1;
            s.history.clear();
            s.listener = None;
        }
        Ok(true)
    }

    pub fn grants(&self) -> Vec<String> {
        self.0
            .lock()
            .unwrap()
            .openai_consent
            .iter()
            .cloned()
            .collect()
    }

    pub fn decide(
        &self,
        runtime: &Runtime,
        workspace: &str,
        provider: &str,
        disclosure: &str,
        allow: bool,
    ) -> Result<(), Error> {
        if provider != "openai" || disclosure != provider::DISCLOSURE {
            return Err(Error::BadRequest);
        }
        let mut store = self.0.lock().unwrap();
        let mut affected: Vec<_> = store
            .sessions
            .iter()
            .filter(|s| s.snapshot.workspace_id == workspace && s.snapshot.selection.online())
            .map(|s| s.snapshot.session_id.clone())
            .collect();
        if affected.is_empty() {
            return Err(Error::BadRequest);
        }
        if allow {
            if store.changing_credentials {
                return Err(Error::Busy);
            }
            store.openai_consent.insert(workspace.to_owned());
        } else {
            store.openai_consent.remove(workspace);
            if let Some(probe) = &store.probe
                && affected.contains(&probe.session)
            {
                affected.push(probe.worker.clone());
            }
            runtime
                .invalidate(affected)
                .map_err(|_| Error::Unavailable)?;
        }
        Ok(())
    }

    // The native dialog must not hold the session mutex. Exclude starts until its guard drops.
    pub fn begin_credential_change(&self, runtime: &Runtime) -> Result<CredentialChange, Error> {
        let mut store = self.0.lock().unwrap();
        if store.busy() {
            return Err(Error::Busy);
        }
        let affected = store
            .sessions
            .iter()
            .filter(|s| s.snapshot.selection.online())
            .map(|s| s.snapshot.session_id.clone())
            .collect();
        runtime
            .invalidate(affected)
            .map_err(|_| Error::Unavailable)?;
        store.changing_credentials = true;
        Ok(CredentialChange(self.0.clone()))
    }

    pub fn list(&self) -> Vec<String> {
        self.0
            .lock()
            .unwrap()
            .sessions
            .iter()
            .map(|s| s.snapshot.session_id.clone())
            .collect()
    }

    pub fn active(&self) -> Option<String> {
        self.0
            .lock()
            .unwrap()
            .sessions
            .iter()
            .find(|s| s.active())
            .map(|s| s.snapshot.session_id.clone())
    }

    pub fn snapshot(&self, session: &str) -> Result<Snapshot, Error> {
        Ok(self.0.lock().unwrap().session(session)?.snapshot.clone())
    }

    /// Replay and install the new listener under one lock. The sink must only enqueue.
    pub fn subscribe(
        &self,
        session: &str,
        after: u64,
        sink: impl Fn(Change) -> bool + Send + 'static,
    ) -> Result<(), Error> {
        let mut store = self.0.lock().unwrap();
        let s = store.session(session)?;
        let current = s.snapshot.revision;
        if after > current || current - after > s.history.len() as u64 {
            return Err(Error::Resync);
        }
        for event in s.history.iter().filter(|e| e.revision > after) {
            if !sink(event.clone()) {
                return Err(Error::Unavailable);
            }
        }
        s.listener = Some(Box::new(sink));
        Ok(())
    }

    pub fn start(
        &self,
        runtime: &Runtime,
        session: &str,
        request: &str,
        text: &str,
    ) -> Result<RunState, Error> {
        self.start_with(runtime, session, request, text, || Err(Error::Credentials))
    }

    pub fn start_with(
        &self,
        runtime: &Runtime,
        session: &str,
        request: &str,
        text: &str,
        credential: impl FnOnce() -> Result<String, Error>,
    ) -> Result<RunState, Error> {
        if request.trim().is_empty()
            || request.len() > 128
            || text.trim().is_empty()
            || text.len() > 32 * 1024
        {
            return Err(Error::BadRequest);
        }
        let mut store = self.0.lock().unwrap();
        let s = store.session(session)?;
        if let Some(d) = &s.durable {
            match d.index.replay(session, request, text) {
                Ok(Some(previous)) => {
                    return Ok(s
                        .requests
                        .get(request)
                        .map(|(_, state)| state.clone())
                        .unwrap_or_else(|| RunState::recovered(previous, s.snapshot.selection)));
                }
                Err(xiuer_store::Error::Unsafe) => return Err(Error::BadRequest),
                Err(e) => return Err(e.into()),
                Ok(None) => (),
            }
        }
        // Replays remain valid while this or another session is busy.
        if let Some((index, accepted)) = s.requests.get(request) {
            if s.snapshot.messages[*index].text != text {
                return Err(Error::BadRequest);
            }
            return Ok(s
                .snapshot
                .run
                .as_ref()
                .filter(|run| run.run_id == accepted.run_id)
                .unwrap_or(accepted)
                .clone());
        }
        if store.busy() {
            return Err(Error::Busy);
        }
        let s = store.session(session)?;
        if s.snapshot.history_error || s.durable.as_ref().is_some_and(|d| d.unread) {
            return Err(Error::History);
        }
        if !s.workspace_available() {
            return Err(Error::Workspace);
        }
        if s.snapshot.mode == AccessMode::Confirm
            && let Some(d) = &s.durable
            && !d
                .index
                .can_propose(&s.snapshot.workspace_id, &d.identity, &s.cwd)?
        {
            return Err(Error::Review);
        }
        let archive = s.archive(Some(request))?;
        let model = Model::resolve(s.snapshot.selection.provider, s.snapshot.selection.model)?;
        let cwd = s.cwd.clone();
        let workspace = s.snapshot.workspace_id.clone();
        if model.online() && !store.openai_consent.contains(&workspace) {
            return Err(Error::Consent);
        }
        let route = store.network.resolve(model).map_err(Error::Proxy)?;
        let attempt = Attempt::started(&route);
        let key = if model.online() {
            match credential() {
                Ok(key) if !key.is_empty() => Some(key),
                other => {
                    runtime
                        .invalidate(vec![session.to_owned()])
                        .map_err(|_| Error::Unavailable)?;
                    return Err(other.err().unwrap_or(Error::Credentials));
                }
            }
        } else {
            None
        };
        let s = store.session(session)?;
        let run = runtime
            .start_for(
                Some(session.to_owned()),
                text,
                Launch {
                    diagnostic: false,
                    model,
                    route: Some(route),
                    cwd,
                    key,
                    archive,
                },
            )
            .map_err(|e| match e {
                Fault::Busy => Error::Busy,
                Fault::Storage => Error::Database,
                Fault::BadRequest => Error::BadRequest,
                _ => Error::Unavailable,
            })?;
        s.attempt = Some(attempt);
        let run_id = run.id;
        let state = RunState {
            run_id: run_id.clone(),
            state: "starting",
            stop_requested: false,
            reason: None,
            attempt: None,
        };
        let book = self.0.clone();
        let owner = session.to_owned();
        let key = request.to_owned();
        let task_id = run_id.clone();
        // Hold the book lock through registration, including very fast fixture responses.
        let task = thread::Builder::new()
            .name("session-events".into())
            .spawn(move || {
                for event in run.events {
                    let mut store = book.lock().unwrap();
                    let Ok(s) = store.session(&owner) else { return };
                    s.apply(&task_id, event);
                    if let Some((_, last)) = s.requests.get_mut(&key) {
                        *last = s.snapshot.run.clone().unwrap();
                    }
                }
            });
        let Ok(task) = task else {
            runtime.cancel(&run_id);
            if let Some(d) = &s.durable {
                d.index.update(
                    session,
                    &run_id,
                    "interrupted",
                    true,
                    None,
                    s.snapshot.revision + 1,
                )?;
            }
            return Err(Error::Unavailable);
        };
        runtime.track_consumer(task);
        let user = Message {
            role: "user",
            run_id: run_id.clone(),
            message_id: run_id,
            text: text.to_owned(),
        };
        let view = &mut s.snapshot;
        if view.messages.is_empty() {
            view.title = text
                .trim()
                .lines()
                .next()
                .unwrap()
                .chars()
                .take(32)
                .collect();
        }
        s.requests
            .insert(request.to_owned(), (view.messages.len(), state.clone()));
        view.file_outcome = None;
        view.pending_approval = None;
        view.run = Some(state.clone());
        view.messages.push(user.clone());
        s.changed(Some(user));
        Ok(state)
    }

    pub fn cancel(
        &self,
        runtime: &Runtime,
        session: &str,
        run_id: &str,
    ) -> Result<RunState, Error> {
        let mut store = self.0.lock().unwrap();
        let s = store.session(session)?;
        let run = s
            .snapshot
            .run
            .as_ref()
            .filter(|run| run.run_id == run_id)
            .ok_or(Error::BadRequest)?;
        if run.active() && !run.stop_requested && runtime.cancel(run_id) {
            s.apply(run_id, Event::Cancelling);
        }
        Ok(s.snapshot.run.clone().unwrap())
    }
}
