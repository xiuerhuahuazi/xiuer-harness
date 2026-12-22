use crate::{Fault, wire};
use crossbeam_channel::{Receiver, Sender, bounded};
use serde_json::Value;
use std::{
    io::{self, BufReader, Write},
    process::{Child, Command, Stdio},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

pub type Incoming = Result<Vec<u8>, Fault>;

// A blocked OS pipe must not block the supervisor's cancellation deadline.
pub struct Pipe {
    child: Child,
    outgoing: Option<Sender<Value>>,
    incoming: Option<Receiver<Incoming>>,
    threads: Vec<JoinHandle<()>>,
}

impl Pipe {
    pub fn spawn(
        mut command: Command,
        config: &crate::provider::Launch,
        home: &std::path::Path,
    ) -> io::Result<Self> {
        if !std::path::Path::new(command.get_program()).is_absolute()
            || !command.get_current_dir().is_some_and(|p| p.is_absolute())
        {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        command.env_clear();
        if config.model != crate::provider::MOCK || config.archive.is_some() {
            if !config.cwd.is_absolute() || !home.is_absolute() {
                return Err(io::ErrorKind::InvalidInput.into());
            }
            command
                .env("HOME", home)
                .env("USERPROFILE", home)
                .env("PI_CODING_AGENT_DIR", home.join("agent"))
                .env("PI_OFFLINE", "1")
                .env("XIUER_WORKSPACE", &config.cwd);
            if config.diagnostic {
                if config.archive.is_some() {
                    return Err(io::ErrorKind::InvalidInput.into());
                }
                command.env("XIUER_DIAGNOSTIC", "1");
            }
            if let Some(archive) = &config.archive {
                command
                    .env("XIUER_TREE", &archive.path)
                    .env("XIUER_PI_ID", &archive.pi_id)
                    .env("XIUER_WORKSPACE_ID", &archive.workspace);
                if archive.inspect {
                    command.env("XIUER_INSPECT", "1");
                }
            }
            if config.model.online() && !config.archive.as_ref().is_some_and(|a| a.inspect) {
                let route = config
                    .route
                    .as_ref()
                    .ok_or(io::ErrorKind::PermissionDenied)?;
                if let Some(endpoint) = &route.endpoint {
                    command.env("XIUER_HTTPS_PROXY", endpoint);
                }
                command.env(
                    "XIUER_PROVIDER_KEY",
                    config.key.as_ref().ok_or(io::ErrorKind::PermissionDenied)?,
                );
            }
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x08000000); // CREATE_NO_WINDOW
            if let Some(root) = std::env::var_os("SystemRoot") {
                command.env("SystemRoot", root);
            }
        }
        let (frames, incoming) = bounded(8);
        let (outgoing, writes) = bounded::<Value>(crate::tools::QUEUE_LIMIT + 8);
        let child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        #[cfg(feature = "acceptance")]
        crate::acceptance::CHILDREN.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let mut pipe = Self {
            child,
            outgoing: Some(outgoing),
            incoming: Some(incoming),
            threads: vec![],
        };
        let mut reader = BufReader::new(pipe.child.stdout.take().unwrap());
        let mut writer = pipe.child.stdin.take().unwrap();
        let errors = frames.clone();
        pipe.threads
            .push(
                thread::Builder::new()
                    .name("worker-reader".into())
                    .spawn(move || {
                        loop {
                            let frame = wire::read_line(&mut reader);
                            let failed = frame.is_err();
                            if frames.send(frame).is_err() || failed {
                                break;
                            }
                        }
                    })?,
            );
        pipe.threads
            .push(
                thread::Builder::new()
                    .name("worker-writer".into())
                    .spawn(move || {
                        for frame in writes {
                            let mut payload = serde_json::to_vec(&frame).unwrap();
                            if payload.len() > wire::LIMIT {
                                let _ = errors.send(Err(Fault::TooLarge));
                                break;
                            }
                            payload.push(b'\n');
                            if writer
                                .write_all(&payload)
                                .and_then(|_| writer.flush())
                                .is_err()
                            {
                                let _ = errors.send(Err(Fault::WorkerLost));
                                break;
                            }
                        }
                    })?,
            );
        Ok(pipe)
    }

    pub fn recv(&self) -> &Receiver<Incoming> {
        self.incoming.as_ref().unwrap()
    }

    pub fn send(&self, frame: Value) -> Result<(), Fault> {
        self.outgoing
            .as_ref()
            .unwrap()
            .try_send(frame)
            .map_err(|_| Fault::WorkerLost)
    }

    pub fn finish(&mut self, deadline: Instant) {
        self.outgoing.take();
        while Instant::now() < deadline && matches!(self.child.try_wait(), Ok(None)) {
            thread::sleep(Duration::from_millis(10));
        }
    }
}

impl Drop for Pipe {
    fn drop(&mut self) {
        // Disconnect both queues before joining. Only this exact child is ever signalled.
        self.incoming.take();
        self.outgoing.take();
        if !matches!(self.child.try_wait(), Ok(Some(_))) {
            let _ = self.child.kill();
        }
        if self.child.wait().is_ok() {
            #[cfg(feature = "acceptance")]
            crate::acceptance::CHILDREN.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
        }
        for thread in self.threads.drain(..) {
            let _ = thread.join();
        }
    }
}
