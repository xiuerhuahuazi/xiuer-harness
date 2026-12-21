//! Desktop ownership of the application lock and trusted adapter installation.
mod desktop;
mod vault;
pub use desktop::{builder, handle_event};
use std::{
    fs::{self, File, TryLockError},
    io,
    path::{Path, PathBuf},
    process::Command,
    sync::Arc,
};
use xiuer_harness::{
    Runtime,
    sessions::{Index, Sessions},
};

pub struct DesktopRuntime {
    // Drop order matters: join the supervisor and reap the worker before unlocking.
    pub harness: Arc<Runtime>,
    pub index: Index,
    pub sessions: Sessions,
    vault: vault::Vault,
    projects: Vec<desktop::Project>,
    available: bool,
    lock: Arc<File>,
}

impl DesktopRuntime {
    pub fn open_system(data: &Path, resources: &Path) -> io::Result<Self> {
        let mut host = Self::open(data, resources)?;
        host.vault = vault::Vault::System;
        Ok(host)
    }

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
        let index = Index::open(data).map_err(|_| io::Error::other("local history unavailable"))?;
        let sessions = Sessions::restore(index.clone())
            .map_err(|_| io::Error::other("cannot load history index"))?;
        let projects = index
            .workspaces()
            .map_err(|_| io::Error::other("cannot load projects"))?
            .into_iter()
            .map(desktop::Project::from)
            .collect();
        let (node, root) = installation(resources);
        let mock = root.join("packages/pi-worker/dist/mock.js");
        let sdk = root.join("packages/pi-worker/dist/sdk.js");
        let available =
            node.is_file() && sdk.is_file() && (!cfg!(debug_assertions) || mock.is_file());
        let harness = Runtime::with_adapter(data.join("pi-home"), move |model| {
            let mut command = Command::new(&node);
            let entry = if model == xiuer_harness::provider::MOCK {
                &mock
            } else {
                &sdk
            };
            command.current_dir(&root).arg(entry);
            Ok(command)
        })
        .map_err(|_| io::Error::other("cannot initialize supervisor"))?;
        Ok(Self {
            harness: Arc::new(harness),
            index,
            sessions,
            vault: vault::Vault::Disabled,
            projects,
            available,
            lock: Arc::new(lock),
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
