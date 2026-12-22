use crate::{
    approval::{Closed, Review},
    protocol::{Bridge, Effect, id},
    provider::{Launch, MOCK, Model},
    tools::{Batch, Receipt},
    transport::{Incoming, Pipe},
};
use crossbeam_channel::{Receiver, Sender, after, at, bounded, never, select_biased};
use std::{
    collections::HashSet,
    hash::{BuildHasher, RandomState},
    io,
    path::PathBuf,
    process::Command,
    sync::{Arc, Mutex},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

const HANDSHAKE: Duration = Duration::from_secs(10);
const CANCEL: Duration = Duration::from_millis(4500); // Leave room to kill and reap within five seconds.
const CLOSE: Duration = Duration::from_millis(2800);
const QUEUE: usize = 256;
const CONSUMER_GRACE: Duration = Duration::from_secs(1);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    Storage,
    BadRequest,
    Busy,
    Unavailable,
    UnsupportedVersion,
    ToolsetMismatch,
    Protocol,
    TooLarge,
    WorkerLost,
    Timeout,
    SlowConsumer,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    Completed,
    Handled,
    Failed(String),
    Cancelled,
    Interrupted(Fault),
}

#[derive(Debug, PartialEq, Eq)]
pub enum Event {
    Started,
    Tool(Box<xiuer_store::Tool>),
    Approval(Box<crate::Approval>),
    ApprovalClosed { id: String, reason: &'static str },
    Reconciled(crate::FileResult),
    Retrying { attempt: u64, delay_ms: u64 },
    Delta { message_id: String, text: String },
    Final { message_id: String, text: String },
    Cancelling,
    Finished(Outcome),
}

pub struct Run {
    pub id: String,
    pub epoch: String,
    pub events: Receiver<Event>,
}

enum Control {
    Start(
        Option<String>,
        String,
        Box<Launch>,
        Sender<Result<Run, Fault>>,
    ),
    Invalidate(Vec<String>, Sender<()>),
    Decision(String, String, bool, Sender<bool>),
    Focus(String, Sender<()>),
    Cancel(String, Sender<bool>),
    Shutdown,
}

pub struct Runtime {
    home: PathBuf,
    launch: Arc<dyn Fn(Model) -> io::Result<Command> + Send + Sync>,
    controls: Sender<Control>,
    supervisor: Option<JoinHandle<()>>,
    consumers: Mutex<Vec<JoinHandle<()>>>,
}

impl Runtime {
    /// The desktop supplies its fixed executable and adapter, never a WebView command.
    pub fn new(
        launch: impl Fn() -> io::Result<Command> + Send + Sync + 'static,
    ) -> Result<Self, Fault> {
        Self::with_adapter(PathBuf::new(), move |_| launch())
    }

    pub fn with_adapter(
        home: PathBuf,
        launch: impl Fn(Model) -> io::Result<Command> + Send + Sync + 'static,
    ) -> Result<Self, Fault> {
        let (controls, requests) = bounded(8);
        let session = id()?;
        let launch = Arc::new(launch);
        let spawn = launch.clone();
        let base = home.clone();
        let supervisor = thread::Builder::new()
            .name("harness".into())
            .spawn(move || Driver::new(session, base).serve(requests, |m| spawn(m)))
            .map_err(|_| Fault::Unavailable)?;
        Ok(Self {
            home,
            launch,
            controls,
            supervisor: Some(supervisor),
            consumers: Mutex::default(),
        })
    }

    pub(crate) fn track_consumer(&self, task: JoinHandle<()>) {
        let mut tasks = self.consumers.lock().unwrap();
        tasks.retain(|t| !t.is_finished());
        tasks.push(task);
    }

    pub fn start(&self, text: &str) -> Result<Run, Fault> {
        self.start_for(
            None,
            text,
            Launch {
                diagnostic: false,
                model: MOCK,
                route: None,
                cwd: PathBuf::new(),
                key: None,
                archive: None,
            },
        )
    }

    pub fn decide_approval(&self, window: &str, id: &str, approve: bool) -> bool {
        let (tx, rx) = bounded(1);
        self.controls
            .send(Control::Decision(window.into(), id.into(), approve, tx))
            .is_ok()
            && rx.recv().unwrap_or(false)
    }

    pub fn focus(&self, session: &str) -> Result<(), Fault> {
        let (tx, rx) = bounded(1);
        self.controls
            .send(Control::Focus(session.into(), tx))
            .map_err(|_| Fault::Unavailable)?;
        rx.recv().map_err(|_| Fault::Unavailable)
    }

    pub(crate) fn invalidate(&self, sessions: Vec<String>) -> Result<(), Fault> {
        let (tx, rx) = bounded(1);
        self.controls
            .send(Control::Invalidate(sessions, tx))
            .map_err(|_| Fault::Unavailable)?;
        rx.recv().map_err(|_| Fault::Unavailable)
    }

    pub(crate) fn start_for(
        &self,
        session: Option<String>,
        text: &str,
        config: Launch,
    ) -> Result<Run, Fault> {
        if text.len() > 32 * 1024 || text.trim().is_empty() {
            return Err(Fault::BadRequest);
        }
        let (tx, rx) = bounded(1);
        self.controls
            .send(Control::Start(
                session,
                text.to_owned(),
                Box::new(config),
                tx,
            ))
            .map_err(|_| Fault::Unavailable)?;
        rx.recv().map_err(|_| Fault::Unavailable)?
    }

    pub(crate) fn probe(
        &self,
        worker: String,
        model: Model,
        route: crate::network::Route,
        key: Option<String>,
    ) -> Result<Run, Fault> {
        // Fresh worker identity and private logical cwd. No archive, file grants or chat text.
        self.start_for(
            Some(worker),
            "请只回复「连接成功」。",
            Launch {
                model,
                cwd: self.home.clone(),
                key,
                route: Some(route),
                archive: None,
                diagnostic: true,
            },
        )
    }

    // The credential-free reader cannot send run.start or displace the foreground worker.
    pub(crate) fn inspect(
        &self,
        session: &str,
        config: &Launch,
    ) -> Result<(Vec<crate::sessions::Message>, bool), Fault> {
        if config.key.is_some()
            || !config
                .archive
                .as_ref()
                .is_some_and(|a| a.inspect && a.resume)
        {
            return Err(Fault::BadRequest);
        }
        let mut bridge = Bridge::new(session, config.model)?;
        let mut pipe = (self.launch)(config.model)
            .and_then(|cmd| Pipe::spawn(cmd, config, &self.home))
            .map_err(|_| Fault::Unavailable)?;
        pipe.send(bridge.open(config.archive.as_ref()))?;
        let deadline = Instant::now() + HANDSHAKE;
        let retired = HashSet::new();
        loop {
            let line = pipe
                .recv()
                .recv_deadline(deadline)
                .map_err(|_| Fault::Timeout)??;
            match bridge.accept(line, &retired)? {
                Effect::Ignore => continue,
                Effect::Ready => break,
                _ => return Err(Fault::Protocol),
            }
        }
        pipe.send(bridge.close())?;
        let line = pipe
            .recv()
            .recv_deadline(deadline)
            .map_err(|_| Fault::Timeout)??;
        if !matches!(bridge.accept(line, &retired)?, Effect::Closed) {
            return Err(Fault::Protocol);
        }
        pipe.finish(deadline);
        Ok((bridge.history, bridge.truncated))
    }

    /// A stale stop can never affect the next run.
    pub fn cancel(&self, run_id: &str) -> bool {
        let (tx, rx) = bounded(1);
        self.controls
            .send(Control::Cancel(run_id.to_owned(), tx))
            .is_ok()
            && rx.recv().unwrap_or(false)
    }
}

impl Drop for Runtime {
    fn drop(&mut self) {
        let _ = self.controls.send(Control::Shutdown);
        if let Some(supervisor) = self.supervisor.take() {
            let _ = supervisor.join();
        }
        // Flush the terminal state before the desktop releases its data directory lock.
        for task in self.consumers.get_mut().unwrap().drain(..) {
            let _ = task.join();
        }
    }
}

struct Job {
    tools: Batch,
    reconciled: Option<Receipt>,
    id: String,
    pending: Option<String>,
    events: Sender<Event>,
    stopping: bool,
}

struct Worker {
    pipe: Pipe,
    bridge: Bridge,
    model: Model,
    credential_tag: Option<u64>,
    route: Option<crate::network::Route>,
}

struct Driver {
    home: PathBuf,
    key_tags: RandomState,
    session: String,
    worker: Option<Worker>,
    retired: HashSet<String>,
    job: Option<Job>,
    deadline: Option<Instant>,
}

impl Driver {
    fn new(session: String, home: PathBuf) -> Self {
        Self {
            home,
            key_tags: RandomState::new(),
            session,
            worker: None,
            retired: HashSet::new(),
            job: None,
            deadline: None,
        }
    }

    fn serve(mut self, controls: Receiver<Control>, launch: impl Fn(Model) -> io::Result<Command>) {
        let offline = never();
        let idle = never();
        let no_check = never();
        let mut stalled_since = None;
        loop {
            if self.deadline.is_some_and(|time| Instant::now() >= time) {
                self.interrupt(Fault::Timeout);
            }
            if self.expired()
                && let Err(fault) = self.dismiss("expired")
            {
                self.interrupt(fault);
            }
            // Backpressure the reader, never the controls. Reserve Cancelling and Finished.
            // During cancellation the bridge ignores progress and drains to the receipt.
            let full = self.job.as_ref().is_some_and(|job| {
                // A review can emit two events from one frame, and needs room
                // to close the panel and reconcile a file before stopping.
                let reserve = if job.tools.review.is_some() { 5 } else { 2 };
                !job.stopping && job.events.len() >= QUEUE - reserve
            });
            let (frames, wake) = if full {
                if stalled_since.get_or_insert_with(Instant::now).elapsed() >= CONSUMER_GRACE {
                    self.interrupt(Fault::SlowConsumer);
                    continue;
                }
                (&offline, after(Duration::from_millis(2)))
            } else {
                stalled_since = None;
                let frames = self
                    .worker
                    .as_ref()
                    .map(|w| w.pipe.recv())
                    .unwrap_or(&offline);
                (frames, self.deadline.map(at).unwrap_or_else(never))
            };
            let results = self
                .job
                .as_ref()
                .filter(|_| !full)
                .map(|j| &j.tools.results)
                .unwrap_or(&idle);
            let review = self.job.as_ref().and_then(|j| j.tools.review.as_ref());
            let expiry = review
                .and_then(Review::deadline)
                .map(at)
                .unwrap_or_else(never);
            let checks = review
                .filter(|_| !full)
                .map(|r| &r.checks)
                .unwrap_or(&no_check);
            let committed = if self.job.as_ref().is_some_and(|j| j.reconciled.is_some()) {
                after(Duration::ZERO)
            } else {
                never()
            };
            select_biased! {
                recv(expiry) -> _ => continue,
                recv(wake) -> _ => continue,
                recv(controls) -> command => match command {
                    Ok(Control::Start(session, text, config, reply)) => {
                        let _ = reply.send(self.start(session, text, *config, &launch));
                    }
                    Ok(Control::Decision(window,id,approve,reply)) => {
                        let result=self.decide(&window,&id,approve);
                        let _=reply.send(matches!(result,Ok(true)));
                        if let Err(fault)=result {self.interrupt(fault);}
                    }
                    Ok(Control::Focus(session,reply)) => {
                        let here=session==self.session;
                        if let Some(review)=self.job.as_mut().and_then(|j|j.tools.review.as_mut()){
                            review.set_focus(here);
                        }
                        if !here && let Err(fault)=self.dismiss("superseded") {self.interrupt(fault);}
                        let _=reply.send(());
                    }
                    Ok(Control::Invalidate(sessions, reply)) => {
                        if sessions.contains(&self.session) {
                            // Revoke immediately, even while handshaking or waiting for a provider.
                            self.retire();
                            self.finish(Outcome::Cancelled);
                        }
                        let _ = reply.send(());
                    }
                    Ok(Control::Cancel(run, reply)) => {
                        let matches = self.job.as_ref().is_some_and(|job| job.id == run);
                        if matches && let Err(fault) = self.cancel() { self.interrupt(fault); }
                        let _ = reply.send(matches);
                    }
                    _ => break,
                },
                recv(committed) -> _ => {
                    let receipt=self.job.as_mut().unwrap().reconciled.take().unwrap();
                    if let Err(fault)=self.reply(receipt) {self.interrupt(fault);}
                },
                recv(results) -> result => {
                    if let Err(fault)=result.map_err(|_|Fault::Unavailable).and_then(|receipt|self.reply(receipt)) {
                        self.interrupt(fault);
                    }
                },
                recv(frames) -> frame => {
                    if let Err(fault) = self.receive(frame.unwrap_or(Err(Fault::WorkerLost))) {
                        self.interrupt(fault);
                    }
                },
                recv(checks) -> checked => {
                    if let Err(fault)=self.checked(checked.unwrap_or(Err(xiuer_workspace::Error::Io))) {
                        self.interrupt(fault);
                    }
                }
            }
        }
        self.shutdown();
    }

    fn start(
        &mut self,
        session: Option<String>,
        text: String,
        config: Launch,
        launch: impl Fn(Model) -> io::Result<Command>,
    ) -> Result<Run, Fault> {
        if self.job.is_some() {
            return Err(Fault::Busy);
        }
        // Browsing a session never displaces a worker. A new submission can switch idle pipes.
        if let Some(session) = session
            && self.session != session
        {
            self.shutdown();
            self.retire();
            self.session = session;
        }
        let model = config.model;
        // Catch out-of-app key replacement too. The supervisor never retains the key itself.
        let credential_tag = config.key.as_ref().map(|key| self.key_tags.hash_one(key));
        if self.worker.as_ref().is_some_and(|w| {
            w.model != model
                || w.credential_tag != credential_tag
                || w.route != config.route
                || w.bridge.mode != config.archive.as_ref().map(|a| a.mode).unwrap_or_default()
        }) {
            self.retire();
        }
        let run_id = id()?;
        let tools = Batch::new(&config, &run_id)?;
        if self.worker.is_none() {
            let mut bridge = Bridge::new(&self.session, model)?;
            let pipe = launch(model)
                .and_then(|command| Pipe::spawn(command, &config, &self.home))
                .map_err(|_| Fault::Unavailable)?;
            pipe.send(bridge.open(config.archive.as_ref()))?;
            self.deadline = Some(Instant::now() + HANDSHAKE);
            self.worker = Some(Worker {
                pipe,
                bridge,
                model,
                credential_tag,
                route: config.route,
            });
        }
        let epoch = self.worker.as_ref().unwrap().bridge.epoch.clone();
        // Persist idempotency and ownership before the prompt can leave the harness.
        if let Some(a) = config.archive
            && a.index
                .begin(
                    &self.session,
                    &run_id,
                    &a.request,
                    &epoch,
                    &text,
                    a.revision,
                )
                .is_err()
        {
            self.retire();
            self.deadline = None;
            return Err(Fault::Storage);
        }
        let (tx, events) = bounded(QUEUE);
        self.job = Some(Job {
            tools,
            reconciled: None,
            id: run_id.clone(),
            pending: Some(text),
            events: tx,
            stopping: false,
        });
        if self.deadline.is_none()
            && let Err(fault) = self.submit()
        {
            self.interrupt(fault);
        }
        Ok(Run {
            id: run_id,
            epoch,
            events,
        })
    }

    fn submit(&mut self) -> Result<(), Fault> {
        let job = self.job.as_mut().ok_or(Fault::Protocol)?;
        let worker = self.worker.as_mut().unwrap();
        let text = job.pending.take().ok_or(Fault::Protocol)?;
        self.deadline = None;
        worker.pipe.send(worker.bridge.start(&job.id, text)?)
    }

    fn progress(&self, event: Event) -> Result<(), Fault> {
        let tx = &self.job.as_ref().ok_or(Fault::Protocol)?.events;
        tx.try_send(event).map_err(|_| Fault::SlowConsumer)
    }

    fn expired(&self) -> bool {
        self.job
            .as_ref()
            .and_then(|j| j.tools.review.as_ref())
            .and_then(Review::deadline)
            .is_some_and(|t| Instant::now() >= t)
    }

    fn decide(&mut self, window: &str, id: &str, approve: bool) -> Result<bool, Fault> {
        let Some(review) = self
            .job
            .as_mut()
            .filter(|j| !j.stopping)
            .and_then(|j| j.tools.review.as_mut())
        else {
            return Ok(false);
        };
        if !review.accepts(window, id, Instant::now()) {
            return Ok(false);
        }
        if approve {
            review.check()?;
        } else {
            self.dismiss("rejected")?;
        }
        Ok(true)
    }

    fn closed(&mut self, closed: Closed) -> Result<(), Fault> {
        let job = self.job.as_mut().ok_or(Fault::Protocol)?;
        job.tools.record(&closed)?;
        self.progress(Event::ApprovalClosed {
            id: closed.id,
            reason: closed.reason,
        })?;
        if let Some(receipt) = closed.receipt {
            self.reply(receipt)?;
        }
        Ok(())
    }

    fn dismiss(&mut self, reason: &'static str) -> Result<(), Fault> {
        if let Some(review) = self.job.as_mut().and_then(|j| j.tools.review.as_mut())
            && let Some(closed) = review.close(reason)?
        {
            self.closed(closed)?;
        }
        Ok(())
    }

    fn checked(&mut self, check: Result<(), xiuer_workspace::Error>) -> Result<(), Fault> {
        if self.expired() {
            return self.dismiss("expired");
        }
        if check.is_err() {
            return self.dismiss("conflict");
        }
        let job = self.job.as_mut().ok_or(Fault::Protocol)?;
        let review = job.tools.review.as_mut().ok_or(Fault::Protocol)?;
        // The serialized point of no return. A stop before this transaction
        // invalidates the check channel. After it, finish disk reconciliation
        // first, then prioritize queued controls over returning data to Pi.
        let (closed, commit) = review.begin()?;
        let announced = self.closed(closed);
        let job = self.job.as_mut().unwrap();
        let (result, receipt) = job.tools.review.as_mut().unwrap().reconcile(commit)?;
        job.reconciled = Some(receipt);
        self.progress(Event::Reconciled(result))?;
        announced
    }

    fn cancel(&mut self) -> Result<(), Fault> {
        let Some(job) = self.job.as_mut() else {
            return Ok(());
        };
        if job.stopping {
            return Ok(());
        }
        job.stopping = true;
        let pending = job.pending.is_some();
        self.progress(Event::Cancelling)?;
        if pending {
            // Nothing has been submitted. Discard the unopened pipe and the unsent text.
            self.retire();
            self.finish(Outcome::Cancelled);
        } else {
            self.deadline = Some(Instant::now() + CANCEL);
            let w = self.worker.as_mut().unwrap();
            w.pipe.send(w.bridge.cancel())?;
            self.dismiss("cancelled")?;
            if let Some(receipt) = self.job.as_mut().unwrap().reconciled.take() {
                self.reply(receipt)?;
            }
            let pending = self.job.as_mut().unwrap().tools.cancel();
            for receipt in pending {
                self.reply(receipt)?;
            }
        }
        Ok(())
    }

    fn reply(&mut self, receipt: Receipt) -> Result<(), Fault> {
        let job = self.job.as_mut().ok_or(Fault::Protocol)?;
        let (tool, body) = job.tools.finish(receipt)?;
        if let Some(tool) = tool
            && (!job.stopping || job.events.len() < QUEUE - 1)
        {
            self.progress(Event::Tool(Box::new(tool)))?;
        }
        let w = self.worker.as_mut().ok_or(Fault::Protocol)?;
        let body = if self.job.as_ref().is_some_and(|j| j.stopping) {
            serde_json::json!({"toolCallId":body["toolCallId"],"name":body["name"],"ok":false,"error":{"code":"CANCELLED","message":"任务已停止"}})
        } else {
            body
        };
        w.pipe.send(w.bridge.result(body)?)
    }

    fn receive(&mut self, frame: Incoming) -> Result<(), Fault> {
        let w = self.worker.as_mut().unwrap();
        #[cfg(feature = "acceptance")]
        let received = Instant::now();
        match w.bridge.accept(frame?, &self.retired)? {
            Effect::Ignore => (),
            Effect::Ready => self.submit()?,
            Effect::Progress(event) => {
                #[cfg(feature = "acceptance")]
                if matches!(event, Event::Delta { .. }) {
                    let _ = crate::acceptance::FIRST_DELTA.set(received);
                }
                self.progress(event)?;
            }
            Effect::Tool(body) => {
                let job = self.job.as_mut().ok_or(Fault::Protocol)?;
                let (tool, receipt) = job.tools.request(&job.id, body)?;
                if let Some(tool) = tool {
                    let approval = if tool.name == "workspace_patch" {
                        job.tools.review.as_ref().and_then(Review::view)
                    } else {
                        None
                    };
                    self.progress(Event::Tool(Box::new(tool)))?;
                    if let Some(view) = approval {
                        self.progress(Event::Approval(Box::new(view)))?;
                    }
                }
                if let Some(receipt) = receipt {
                    self.reply(receipt)?;
                }
            }
            Effect::Done(outcome) => {
                if matches!(outcome, Outcome::Failed(_))
                    || (w.model != MOCK && matches!(outcome, Outcome::Cancelled))
                {
                    self.retire();
                }
                self.finish(outcome);
            }
            Effect::Closed => return Err(Fault::Protocol),
        }
        Ok(())
    }

    fn finish(&mut self, outcome: Outcome) {
        self.deadline = None;
        if let Some(mut job) = self.job.take() {
            if let Some(review) = job.tools.review.as_mut()
                && let Ok(Some(closed)) = review.close("cancelled")
            {
                let _ = job.tools.record(&closed);
                let _ = job.events.try_send(Event::ApprovalClosed {
                    id: closed.id,
                    reason: closed.reason,
                });
            }
            for tool in job.tools.interrupt() {
                if job.events.len() < QUEUE - 1 {
                    let _ = job.events.try_send(Event::Tool(Box::new(tool)));
                }
            }
            let _ = job.events.try_send(Event::Finished(outcome));
        }
    }

    fn retire(&mut self) {
        if let Some(w) = self.worker.take() {
            self.retired.insert(w.bridge.epoch);
        }
    }

    fn interrupt(&mut self, fault: Fault) {
        self.retire();
        self.finish(Outcome::Interrupted(fault));
    }

    fn shutdown(&mut self) {
        let close_by = Instant::now() + CLOSE;
        let deadline = self.deadline.unwrap_or(close_by).min(close_by);
        if let Err(fault) = self.cancel() {
            return self.interrupt(fault);
        }
        while self.job.is_some() {
            if Instant::now() >= deadline {
                return self.interrupt(Fault::Timeout);
            }
            let w = self.worker.as_ref().unwrap();
            let frame = w
                .pipe
                .recv()
                .recv_deadline(deadline)
                .unwrap_or(Err(Fault::Timeout));
            if let Err(fault) = self.receive(frame) {
                return self.interrupt(fault);
            }
        }
        if let Some(w) = self.worker.as_mut()
            && w.pipe.send(w.bridge.close()).is_ok()
            && let Ok(Ok(line)) = w.pipe.recv().recv_deadline(deadline)
            && matches!(w.bridge.accept(line, &self.retired), Ok(Effect::Closed))
        {
            w.pipe.finish(deadline);
        }
    }
}
