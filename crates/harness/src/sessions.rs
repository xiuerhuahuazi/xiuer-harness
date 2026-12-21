//! In-process session projections. The UI can reconnect without starting a second run.
use crate::{
    Event, Fault, Outcome, Runtime,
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

const HISTORY: usize = 128;
type Sink = Box<dyn Fn(Change) -> bool + Send>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    BadRequest,
    Busy,
    Consent,
    Credentials,
    Model,
    Storage,
    Resync,
    Unavailable,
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
    pub fn active(&self) -> bool {
        matches!(self.state, "starting" | "running" | "cancelling")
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
    #[serde(rename = "text.delta")]
    Delta { message_id: String, delta: String },
    #[serde(rename = "message.final")]
    Final { message_id: String, text: String },
}

struct Session {
    snapshot: Snapshot,
    cwd: PathBuf,
    // Map an accepted client request to its original user message and last known state.
    requests: HashMap<String, (usize, RunState)>,
    history: VecDeque<Change>,
    listener: Option<Sink>,
}

impl Session {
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
            || (run.stop_requested && !matches!(event, Event::Finished(_)))
        {
            return;
        }
        match event {
            Event::Started => run.state = "running",
            Event::Retrying { attempt, .. } => run.attempt = Some(attempt),
            Event::Delta { message_id, text } => return self.record_text(message_id, text, false),
            Event::Final { message_id, text } => return self.record_text(message_id, text, true),
            Event::Cancelling => {
                run.stop_requested = true;
                run.state = "cancelling";
            }
            Event::Finished(outcome) => {
                run.attempt = None;
                (run.state, run.reason) = match outcome {
                    Outcome::Completed | Outcome::Handled => ("completed", None),
                    Outcome::Cancelled => ("cancelled", Some("任务已停止。")),
                    Outcome::Failed(code) => ("failed", Some(provider::failure_message(&code))),
                    Outcome::Interrupted(fault) => (
                        "interrupted",
                        Some(match fault {
                            Fault::Timeout => "适配器响应超时，任务已中断。",
                            Fault::WorkerLost => "适配器已断开，任务已中断。",
                            Fault::ToolsetMismatch => provider::failure_message("TOOLSET_MISMATCH"),
                            Fault::SlowConsumer => "接收进度超时，任务已中断。",
                            _ => "适配器返回了异常消息，任务已中断。",
                        }),
                    ),
                };
            }
        }
        self.changed(None);
    }
}

#[derive(Default)]
struct Store {
    sessions: Vec<Session>,
    // One online provider and one disclosure version in this process.
    openai_consent: HashSet<String>,
    changing_credentials: bool,
}

impl Store {
    fn session(&mut self, id: &str) -> Result<&mut Session, Error> {
        self.sessions
            .iter_mut()
            .find(|s| s.snapshot.session_id == id)
            .ok_or(Error::BadRequest)
    }
}

#[derive(Default)]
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
        let snapshot = Snapshot {
            session_id: id().map_err(|_| Error::Unavailable)?,
            workspace_id: workspace_id.to_owned(),
            selection,
            title: "新会话".into(),
            revision: 0,
            run: None,
            messages: vec![],
        };
        self.0.lock().unwrap().sessions.insert(
            0,
            Session {
                snapshot: snapshot.clone(),
                cwd,
                requests: HashMap::new(),
                history: VecDeque::new(),
                listener: None,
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
        if mode != "read" {
            return Err(Error::BadRequest);
        }
        if store.changing_credentials || store.sessions.iter().any(Session::active) {
            return Err(Error::Busy);
        }
        let s = store.session(session)?;
        let selection = Model::resolve(s.snapshot.selection.provider, model)?;
        if selection != s.snapshot.selection {
            runtime
                .invalidate(vec![session.to_owned()])
                .map_err(|_| Error::Unavailable)?;
            s.snapshot.selection = selection;
            s.snapshot.revision += 1;
            s.history.clear();
            s.listener = None;
        }
        Ok(s.snapshot.clone())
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
        let affected: Vec<_> = store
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
            runtime
                .invalidate(affected)
                .map_err(|_| Error::Unavailable)?;
        }
        Ok(())
    }

    // The native dialog must not hold the session mutex. Exclude starts until its guard drops.
    pub fn begin_credential_change(&self, runtime: &Runtime) -> Result<CredentialChange, Error> {
        let mut store = self.0.lock().unwrap();
        if store.changing_credentials || store.sessions.iter().any(Session::active) {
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
        if store.changing_credentials || store.sessions.iter().any(Session::active) {
            return Err(Error::Busy);
        }
        let s = store.session(session)?;
        let model = s.snapshot.selection;
        let cwd = s.cwd.clone();
        let workspace = s.snapshot.workspace_id.clone();
        let key = if model.online() {
            if !store.openai_consent.contains(&workspace) {
                return Err(Error::Consent);
            }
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
            .start_for(Some(session.to_owned()), text, Launch { model, cwd, key })
            .map_err(|e| match e {
                Fault::Busy => Error::Busy,
                Fault::BadRequest => Error::BadRequest,
                _ => Error::Unavailable,
            })?;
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
        if thread::Builder::new()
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
            })
            .is_err()
        {
            runtime.cancel(&run_id);
            return Err(Error::Unavailable);
        }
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
