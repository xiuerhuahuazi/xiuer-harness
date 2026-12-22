//! Model paths remain relative to a root identity checked on every call.
//! The supervisor grants per-run patch access and owns the durable operation log.
mod patch;
mod replacement;
pub use replacement::{Evidence, Observation, stage_name};
#[cfg_attr(unix, path = "unix.rs")]
#[cfg_attr(windows, path = "windows.rs")]
mod platform;
pub use patch::{Diff, Patch, create_practice, is_practice};

use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::{self, Read},
    path::{Component, Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

const LIMIT: usize = 128 * 1024;
const ENTRIES: usize = 200;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Denied,
    InvalidPath,
    NotFound,
    NotText,
    TooLarge,
    Conflict,
    Io,
    Cancelled,
    EmptyText,
    MixedEol,
    StaleRead,
    NoMatch,
    Ambiguous,
    NoChange,
    Busy,
    Limit,
    Expired,
    Review,
}
impl Error {
    pub fn code(self) -> &'static str {
        match self {
            Self::Denied => "DENIED",
            Self::InvalidPath => "INVALID_PATH",
            Self::NotFound => "NOT_FOUND",
            Self::NotText => "NOT_TEXT",
            Self::TooLarge => "TOO_LARGE",
            Self::Conflict => "CONFLICT",
            Self::Io => "IO_ERROR",
            Self::Cancelled => "CANCELLED",
            Self::EmptyText => "EMPTY_TEXT",
            Self::MixedEol => "MIXED_EOL",
            Self::StaleRead => "STALE_READ",
            Self::NoMatch => "NO_MATCH",
            Self::Ambiguous => "AMBIGUOUS_MATCH",
            Self::NoChange => "NO_CHANGE",
            Self::Busy => "WRITE_BUSY",
            Self::Limit => "WRITE_LIMIT",
            Self::Expired => "APPROVAL_EXPIRED",
            Self::Review => "REVIEW_REQUIRED",
        }
    }
}
impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        match e.kind() {
            io::ErrorKind::PermissionDenied => Self::Denied,
            io::ErrorKind::NotFound => Self::NotFound,
            _ => Self::Io,
        }
    }
}
type Result<T> = std::result::Result<T, Error>;

fn component(name: &str) -> Result<()> {
    let key = name.to_lowercase();
    let base = key.split('.').next().unwrap_or_default().trim_end();
    if name.is_empty()
        || name.chars().count() > 255
        || name.ends_with(['.', ' '])
        || name.contains(['\\', '/', '<', '>', ':', '"', '|', '?', '*'])
        || name.chars().any(char::is_control)
        || matches!(
            base,
            "con" | "prn" | "aux" | "nul" | "conin$" | "conout$" | "clock$"
        )
        || ["com", "lpt"].iter().any(|p| {
            base.strip_prefix(p).is_some_and(|n| {
                matches!(
                    n,
                    "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
                )
            })
        })
    {
        return Err(Error::InvalidPath);
    }
    if matches!(
        key.as_str(),
        ".git"
            | ".pi"
            | ".ssh"
            | ".aws"
            | ".codex"
            | "node_modules"
            | ".env"
            | ".npmrc"
            | "auth.json"
            | ".tmp"
    ) || [
        ".env.",
        "credentials",
        "id_rsa",
        "id_ed25519",
        ".xiuer-",
        ".#",
        "~$",
    ]
    .iter()
    .any(|s| key.starts_with(s))
        || [
            ".pem", ".key", ".pfx", ".tmp", ".temp", ".swp", ".swo", ".pending", "~",
        ]
        .iter()
        .any(|s| key.ends_with(s))
    {
        return Err(Error::Denied);
    }
    Ok(())
}

pub fn validate(path: &str, list: bool) -> Result<()> {
    if path == "." && list {
        return Ok(());
    }
    if path.chars().count() > 1024 {
        return Err(Error::InvalidPath);
    }
    path.split('/').try_for_each(component)
}

/// Same format as the v1 history index. Do not migrate a grant by pathname.
pub fn directory_id(path: &Path) -> io::Result<String> {
    let dir = platform::open(None, path, true)?;
    let meta = dir.metadata()?;
    if !meta.is_dir() || platform::link(&meta) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    Ok(platform::identity(&dir)?.0)
}

/// Validate the choice before the native consent prompt. Recheck its identity on acceptance.
pub fn selection(path: &Path, private: &Path) -> Result<(PathBuf, String)> {
    if !path.is_absolute() {
        return Err(Error::Denied);
    }
    #[cfg(windows)]
    if !platform::local_drive(path) {
        return Err(Error::Denied);
    }
    if platform::link(&path.symlink_metadata()?) {
        return Err(Error::Denied);
    }
    let root = path.canonicalize()?;
    let private = private.canonicalize()?;
    let temp = std::env::temp_dir().canonicalize()?;
    if root.parent().is_none()
        || temp.starts_with(&root)
        || private.starts_with(&root)
        || root.starts_with(private)
        || root == Path::new("/private/tmp")
        || root == Path::new("/tmp")
    {
        return Err(Error::Denied);
    }
    for c in root.components() {
        if let Component::Normal(s) = c {
            component(s.to_str().ok_or(Error::Denied)?)?;
        }
    }
    let dir = checked(None, &root, true)?;
    #[cfg(target_os = "macos")]
    if !platform::local_volume(&dir)? {
        return Err(Error::Denied);
    }
    let id = platform::identity(&dir)?.0;
    Ok((root, id))
}

fn verify(file: &File, path: &Path, dir: bool) -> Result<String> {
    let meta = file.metadata()?;
    let (id, links) = platform::identity(file)?;
    let wrong_type = if dir {
        !meta.is_dir()
    } else {
        !meta.is_file() || links != 1
    };
    if platform::link(&meta)
        || wrong_type
        || platform::actual(file)?.as_os_str() != path.as_os_str()
    {
        return Err(Error::Denied);
    }
    Ok(id)
}

fn checked(parent: Option<&File>, path: &Path, dir: bool) -> Result<File> {
    let m = path.symlink_metadata()?;
    if platform::link(&m) || !(if dir { m.is_dir() } else { m.is_file() }) {
        return Err(Error::Denied);
    }
    let file = platform::open(parent, path, dir)?;
    #[cfg(unix)]
    if let Some(parent) = parent {
        use std::os::unix::fs::MetadataExt;
        if file.metadata()?.dev() != parent.metadata()?.dev() {
            return Err(Error::Denied);
        }
    }
    verify(&file, path, dir)?;
    Ok(file)
}

#[derive(Debug, Serialize)]
pub struct Entry {
    pub name: String,
    #[serde(rename = "type")]
    pub kind: &'static str,
}
#[derive(Debug, Serialize)]
pub struct Listing {
    pub entries: Vec<Entry>,
    pub truncated: bool,
}
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Document {
    pub text: String,
    pub sha256: String,
    pub read_token: String,
    #[serde(skip)]
    identity: String,
    #[serde(skip)]
    bom: bool,
    #[serde(skip)]
    readonly: bool,
    #[serde(skip)]
    parent_identity: String,
}

pub struct Scope {
    root: PathBuf,
    identity: String,
    binding: Sha256,
}

struct Target {
    path: PathBuf,
    handles: Vec<File>,
}
impl Target {
    fn parent(&self) -> Result<&File> {
        self.handles.iter().rev().nth(1).ok_or(Error::Denied)
    }
    fn file(&self) -> &File {
        self.handles.last().expect("root is always present")
    }
}

fn hex(value: &[u8]) -> String {
    use std::fmt::Write;
    let mut out = String::with_capacity(value.len() * 2);
    for byte in value {
        write!(&mut out, "{byte:02x}").unwrap();
    }
    out
}

impl Scope {
    pub fn new(root: &Path, identity: &str, workspace: &str, run: &str) -> Result<Self> {
        let mut nonce = [0u8; 32];
        getrandom::fill(&mut nonce).map_err(|_| Error::Io)?;
        let binding = Sha256::new()
            .chain_update(nonce)
            .chain_update(workspace)
            .chain_update([0])
            .chain_update(identity)
            .chain_update([0])
            .chain_update(run)
            .chain_update([0]);
        #[cfg(windows)]
        if !platform::local_drive(root) {
            return Err(Error::Denied);
        }
        let path = root.canonicalize()?;
        #[cfg(windows)]
        let expected = PathBuf::from(format!(
            r"\\?\{}",
            root.to_str()
                .ok_or(Error::Denied)?
                .trim_start_matches(r"\\?\")
        ));
        #[cfg(unix)]
        let expected = root;
        if path.as_os_str() != expected.as_os_str() {
            return Err(Error::Conflict);
        }
        let scope = Self {
            root: path,
            identity: identity.to_owned(),
            binding,
        };
        scope.target(".", true)?;
        Ok(scope)
    }

    fn target(&self, path: &str, list: bool) -> Result<Target> {
        validate(path, list)?;
        let root = checked(None, &self.root, true).map_err(|_| Error::Conflict)?;
        if platform::identity(&root)?.0 != self.identity {
            return Err(Error::Conflict);
        }
        let mut t = Target {
            path: self.root.clone(),
            handles: vec![root],
        };
        if path != "." {
            let mut parts = path.split('/').peekable();
            while let Some(name) = parts.next() {
                t.path.push(name);
                let child = checked(Some(t.file()), &t.path, list || parts.peek().is_some())?;
                t.handles.push(child);
            }
        }
        Ok(t)
    }

    fn recheck(&self, path: &str, t: &Target, list: bool) -> Result<String> {
        let id = verify(t.file(), &t.path, list)?;
        let fresh = self.target(path, list)?;
        if platform::identity(fresh.file())?.0 != id {
            return Err(Error::Conflict);
        }
        Ok(id)
    }

    pub fn list(&self, path: &str, cancel: &AtomicBool) -> Result<Listing> {
        let t = self.target(path, true)?;
        let mut names = BTreeMap::new();
        let prefix_len = if path == "." {
            0
        } else {
            path.chars().count() + 1
        };
        for entry in fs::read_dir(&t.path)? {
            if cancel.load(Ordering::Acquire) {
                return Err(Error::Cancelled);
            }
            let entry = entry?;
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            if component(&name).is_err() || prefix_len + name.chars().count() > 1024 {
                continue;
            }
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if !(kind.is_file() || kind.is_dir())
                || checked(Some(t.file()), &entry.path(), kind.is_dir()).is_err()
            {
                continue;
            }
            names.insert(name, if kind.is_dir() { "directory" } else { "file" });
            if names.len() > ENTRIES + 1 {
                names.pop_last();
            }
        }
        self.recheck(path, &t, true)?;
        Ok(Listing {
            truncated: names.len() > ENTRIES,
            entries: names
                .into_iter()
                .take(ENTRIES)
                .map(|(name, kind)| Entry { name, kind })
                .collect(),
        })
    }

    pub fn read(&self, path: &str) -> Result<Document> {
        let t = self.target(path, false)?;
        let before = t.file().metadata()?;
        if before.len() > LIMIT as u64 {
            return Err(Error::TooLarge);
        }
        let mut bytes = Vec::with_capacity(before.len() as usize);
        t.file().take(LIMIT as u64 + 1).read_to_end(&mut bytes)?;
        if bytes.len() > LIMIT {
            return Err(Error::TooLarge);
        }
        let id = self.recheck(path, &t, false)?;
        if before.len() != bytes.len() as u64
            || before.modified()? != t.file().metadata()?.modified()?
        {
            return Err(Error::Conflict);
        }
        let text = std::str::from_utf8(&bytes).map_err(|_| Error::NotText)?;
        if text
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\r' | '\n' | '\t'))
        {
            return Err(Error::NotText);
        }
        let sha256 = hex(&Sha256::digest(&bytes));
        let read_token = hex(&self
            .binding
            .clone()
            .chain_update(path)
            .chain_update([0])
            .chain_update(&id)
            .chain_update([0])
            .chain_update(&sha256)
            .finalize());
        Ok(Document {
            text: text.strip_prefix('\u{feff}').unwrap_or(text).to_owned(),
            sha256,
            read_token,
            identity: id,
            readonly: before.permissions().readonly(),
            parent_identity: platform::identity(t.parent()?)?.0,
            bom: bytes.starts_with(b"\xef\xbb\xbf"),
        })
    }

    pub fn check_token(&self, path: &str, token: &str) -> Result<()> {
        if self.read(path)?.read_token != token {
            return Err(Error::Conflict);
        }
        Ok(())
    }
}
