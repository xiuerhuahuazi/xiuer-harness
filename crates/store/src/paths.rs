use crate::{Error, Result};
use std::{
    fs, io,
    path::{Path, PathBuf},
};

pub fn identity(root: &Path) -> Result<String> {
    if !root.is_absolute() || !root.is_dir() || link(&root.symlink_metadata()?) {
        return Err(Error::Unsafe);
    }
    Ok(xiuer_workspace::directory_id(root)?)
}

fn link(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        meta.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    meta.is_symlink()
}

pub fn ensure_dir(path: &Path) -> Result<()> {
    #[cfg(unix)]
    let created = {
        use std::os::unix::fs::DirBuilderExt;
        fs::DirBuilder::new().mode(0o700).create(path)
    };
    #[cfg(windows)]
    let created = fs::create_dir(path);
    match created {
        Ok(()) => (),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => (),
        Err(e) => return Err(e.into()),
    }
    identity(path)?;
    Ok(())
}

pub fn regular(path: &Path) -> Result<bool> {
    match path.symlink_metadata() {
        Ok(m) if m.is_file() && !link(&m) => {
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                if m.nlink() != 1 {
                    return Err(Error::Unsafe);
                }
            }
            Ok(true)
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        _ => Err(Error::Unsafe),
    }
}

// Never accept a path from the UI, database or Pi. Derive both leaves from a Rust session ID.
pub fn leaves(root: &Path, id: &str) -> Result<[PathBuf; 2]> {
    if id.len() != 32
        || !id
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    {
        return Err(Error::Unsafe);
    }
    let dir = root.join("pi");
    identity(root)?;
    identity(&dir)?;
    Ok([
        dir.join(format!("{id}.jsonl")),
        dir.join(format!("{id}.pending")),
    ])
}
