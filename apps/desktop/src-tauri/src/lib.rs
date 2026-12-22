//! Desktop ownership of the application lock and trusted adapter installation.
mod desktop;
mod network;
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

// A child being launched concurrently can momentarily share a Unix descriptor.
// Release the lock explicitly after the last host or history reader has finished.
struct InstanceLock(File);
impl Drop for InstanceLock {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

pub struct DesktopRuntime {
    // Drop order matters: join the supervisor and reap the worker before unlocking.
    pub harness: Arc<Runtime>,
    pub index: Index,
    pub sessions: Sessions,
    vault: vault::Vault,
    projects: Vec<desktop::Project>,
    available: bool,
    lock: Arc<InstanceLock>,
}

impl DesktopRuntime {
    pub fn open_system(data: &Path, resources: &Path) -> io::Result<Self> {
        let mut host = Self::open(data, resources)?;
        host.vault = vault::Vault::System;
        host.sessions = host.sessions.with_system_proxy(network::system);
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
        let available = node.is_file()
            && sdk.is_file()
            && mock.is_file()
            && (cfg!(debug_assertions)
                || [
                    "runtime.mjs",
                    "manifest.json",
                    "contracts/bridge.v1.schema.json",
                    "node_modules/@earendil-works/pi-coding-agent/package.json",
                ]
                .iter()
                .all(|file| root.join(file).is_file()));
        let harness = Runtime::with_adapter(data.join("pi-home"), move |model| {
            if !available {
                return Err(io::ErrorKind::NotFound.into());
            }
            let mut command = Command::new(&node);
            command.current_dir(&root).arg("--no-global-search-paths");
            let fixture = model == xiuer_harness::provider::MOCK;
            if cfg!(debug_assertions) {
                command.arg(if fixture { &mock } else { &sdk });
            } else {
                command
                    .arg(root.join("runtime.mjs"))
                    .arg(if fixture { "mock" } else { "sdk" });
            }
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
            lock: Arc::new(InstanceLock(lock)),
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

// Only the application bundle may supply the interpreter and worker in Release.
#[cfg(not(debug_assertions))]
fn installation(resources: &Path) -> (PathBuf, PathBuf) {
    let node = if cfg!(windows) { "node.exe" } else { "node" };
    let runtime = resources.join("runtime");
    (runtime.join(node), runtime)
}

#[cfg(all(test, unix))]
#[test]
fn history_lock_ends_with_its_last_owner_even_during_child_launch() {
    let data = std::env::temp_dir().join(format!("xiuer-fd-lock-{}", std::process::id()));
    fs::create_dir(&data).unwrap();
    let host = DesktopRuntime::open(&data, &data).unwrap();
    let reader = host.lock.clone();
    // Model a temporary duplicate between fork and exec without forking the test harness.
    let duplicate = reader.0.try_clone().unwrap();
    drop(host);
    assert!(
        matches!(DesktopRuntime::open(&data,&data),Err(e) if e.kind()==io::ErrorKind::WouldBlock)
    );
    drop(reader);
    let reopened = DesktopRuntime::open(&data, &data);
    drop(duplicate);
    let ok = reopened.is_ok();
    drop(reopened);
    fs::remove_dir_all(data).unwrap();
    assert!(ok, "a duplicate descriptor retained the history lock");
}
