//! Desktop ownership of the application lock and trusted adapter installation.
mod desktop;
pub use desktop::{builder, handle_event};
use std::{
    fs::{self, File, TryLockError},
    io,
    path::{Path, PathBuf},
    process::Command,
};
use xiuer_harness::{Runtime, sessions::Sessions};

pub struct DesktopRuntime {
    // Drop order matters: join the supervisor and reap the worker before unlocking.
    pub harness: Runtime,
    pub sessions: Sessions,
    projects: Vec<desktop::Project>,
    available: bool,
    _lock: File,
}

impl DesktopRuntime {
    pub fn open(data: &Path, resources: &Path) -> io::Result<Self> {
        fs::create_dir_all(data)?;
        let lock = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(data.join("instance.lock"))?;
        lock.try_lock().map_err(|e| match e {
            TryLockError::WouldBlock => io::Error::from(io::ErrorKind::WouldBlock),
            TryLockError::Error(e) => e,
        })?;
        let (node, root) = installation(resources);
        let entry = root.join("packages/pi-worker/dist/mock.js");
        let available = node.is_file() && entry.is_file();
        let harness = Runtime::new(move || {
            let mut command = Command::new(&node);
            command.current_dir(&root).arg(&entry);
            Ok(command)
        })
        .map_err(|_| io::Error::other("cannot initialize supervisor"))?;
        Ok(Self {
            harness,
            sessions: Sessions::default(),
            projects: Vec::new(),
            available,
            _lock: lock,
        })
    }
}

#[cfg(debug_assertions)]
fn installation(_: &Path) -> (PathBuf, PathBuf) {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(3)
        .unwrap();
    (env!("XIUER_DEV_NODE").into(), root.to_path_buf())
}

// T10 will supply these resources. Never fall back to a PATH lookup in release builds.
#[cfg(not(debug_assertions))]
fn installation(resources: &Path) -> (PathBuf, PathBuf) {
    let node = if cfg!(windows) { "node.exe" } else { "node" };
    (
        resources.join("runtime").join(node),
        resources.to_path_buf(),
    )
}
