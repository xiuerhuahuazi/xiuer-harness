use std::{
    ffi::CString,
    fs::{File, Metadata},
    io,
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::{ffi::OsStrExt, fs::MetadataExt},
    },
    path::{Path, PathBuf},
};

pub fn link(meta: &Metadata) -> bool {
    meta.is_symlink()
}

pub fn open(parent: Option<&File>, path: &Path, dir: bool) -> io::Result<File> {
    let name = if parent.is_some() {
        path.file_name().ok_or(io::ErrorKind::InvalidInput)?
    } else {
        path.as_os_str()
    };
    let name = CString::new(name.as_bytes())?;
    let mut flags = libc::O_RDONLY | libc::O_CLOEXEC | libc::O_NOFOLLOW | libc::O_NONBLOCK;
    if dir {
        flags |= libc::O_DIRECTORY;
    }
    // SAFETY: name is NUL-terminated. The parent, if present, stays open through openat.
    let fd = unsafe {
        libc::openat(
            parent.map_or(libc::AT_FDCWD, AsRawFd::as_raw_fd),
            name.as_ptr(),
            flags,
        )
    };
    if fd == -1 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: openat returned a new owned descriptor.
    Ok(unsafe { File::from_raw_fd(fd) })
}

pub fn identity(file: &File) -> io::Result<(String, u64)> {
    let m = file.metadata()?;
    let created = m
        .created()?
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|_| io::ErrorKind::InvalidData)?;
    Ok((
        format!("{}:{}:{}", m.dev(), m.ino(), created.as_nanos()),
        m.nlink(),
    ))
}

#[cfg(target_os = "macos")]
pub fn actual(file: &File) -> io::Result<PathBuf> {
    use std::ffi::OsStr;
    let mut buf = [0u8; libc::PATH_MAX as usize];
    // SAFETY: F_GETPATH requires a live descriptor and a writable PATH_MAX-sized buffer.
    if unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GETPATH, buf.as_mut_ptr()) } == -1 {
        return Err(io::Error::last_os_error());
    }
    let end = buf
        .iter()
        .position(|&x| x == 0)
        .ok_or(io::ErrorKind::InvalidData)?;
    Ok(OsStr::from_bytes(&buf[..end]).into())
}

#[cfg(not(target_os = "macos"))]
pub fn actual(file: &File) -> io::Result<PathBuf> {
    std::fs::read_link(format!("/proc/self/fd/{}", file.as_raw_fd()))
}

#[cfg(target_os = "macos")]
pub fn local_volume(dir: &File) -> io::Result<bool> {
    let mut stats = std::mem::MaybeUninit::<libc::statfs>::uninit();
    // SAFETY: fstatfs fills the writable struct on success. The descriptor stays live.
    if unsafe { libc::fstatfs(dir.as_raw_fd(), stats.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: fstatfs succeeded.
    Ok(unsafe { stats.assume_init() }.f_flags & libc::MNT_LOCAL as u32 != 0)
}

fn leaf(path: &Path) -> io::Result<CString> {
    Ok(CString::new(
        path.file_name()
            .ok_or(io::ErrorKind::InvalidInput)?
            .as_bytes(),
    )?)
}

// Keep staging, replacement and cleanup anchored to the same verified directory.
pub fn stage(parent: &File, path: &Path) -> io::Result<File> {
    let name = leaf(path)?;
    let flags = libc::O_RDWR | libc::O_CREAT | libc::O_EXCL | libc::O_CLOEXEC | libc::O_NOFOLLOW;
    // SAFETY: The descriptor and NUL-terminated name are live for the call.
    let fd = unsafe {
        libc::openat(
            parent.as_raw_fd(),
            name.as_ptr(),
            flags,
            0o600 as libc::c_int,
        )
    };
    if fd == -1 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: Successful openat transferred a new owned descriptor.
    Ok(unsafe { File::from_raw_fd(fd) })
}

pub fn replace(parent: &File, from: &Path, to: &Path) -> io::Result<()> {
    let (from, to) = (leaf(from)?, leaf(to)?);
    let fd = parent.as_raw_fd();
    // SAFETY: Both names are live single components under the held directory.
    if unsafe { libc::renameat(fd, from.as_ptr(), fd, to.as_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

pub fn discard(parent: &File, path: &Path) -> io::Result<()> {
    let name = leaf(path)?;
    // SAFETY: name and parent remain live until unlinkat returns.
    if unsafe { libc::unlinkat(parent.as_raw_fd(), name.as_ptr(), 0) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

// Only ordinary, reproducible access metadata is supported. Never replace an
// ACL, a resource fork or a user attribute with a plain file.
pub fn access(file: &File) -> io::Result<Vec<u8>> {
    let m = file.metadata()?;
    if m.mode() & 0o7000 != 0 {
        return Err(io::ErrorKind::Unsupported.into());
    }
    #[cfg(target_os = "macos")]
    plain_mac_file(file)?;
    Ok(format!("{}:{}:{}", m.uid(), m.gid(), m.mode() & 0o777).into_bytes())
}

#[cfg(target_os = "macos")]
fn plain_mac_file(file: &File) -> io::Result<()> {
    use std::os::macos::fs::MetadataExt as MacMetadata;
    unsafe extern "C" {
        fn acl_get_fd_np(fd: libc::c_int, kind: libc::c_int) -> *mut libc::c_void;
        fn acl_free(obj: *mut libc::c_void) -> libc::c_int;
    }
    if file.metadata()?.st_flags() != 0 {
        return Err(io::ErrorKind::Unsupported.into());
    }
    let fd = file.as_raw_fd();
    // SAFETY: fd remains live. A returned ACL is owned and freed exactly once.
    let acl = unsafe { acl_get_fd_np(fd, 0x100) }; // ACL_TYPE_EXTENDED
    if !acl.is_null() {
        unsafe {
            acl_free(acl);
        }
        return Err(io::ErrorKind::Unsupported.into());
    }
    let error = io::Error::last_os_error();
    if error.raw_os_error() != Some(libc::ENOENT) {
        return Err(error);
    }
    let mut names = [0u8; 4096];
    // SAFETY: the array is writable for names.len() bytes.
    let size = unsafe { libc::flistxattr(fd, names.as_mut_ptr().cast(), names.len(), 0) };
    if size < 0 {
        return Err(io::Error::last_os_error());
    }
    // Gatekeeper manages provenance on newly created files. Never copy it.
    if names[..size as usize]
        .split(|b| *b == 0)
        .any(|n| !n.is_empty() && n != b"com.apple.provenance")
    {
        return Err(io::ErrorKind::Unsupported.into());
    }
    Ok(())
}

pub fn pin(file: &File, parent: &File, path: &Path) -> io::Result<File> {
    // Directory rename permission alone must never bypass the file's write permission.
    let name = leaf(path)?;
    let flags = libc::O_WRONLY | libc::O_CLOEXEC | libc::O_NONBLOCK | libc::O_NOFOLLOW;
    // SAFETY: name is NUL terminated. No create/truncate flags are passed.
    let fd = unsafe { libc::openat(parent.as_raw_fd(), name.as_ptr(), flags) };
    if fd == -1 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: openat returned a new owned descriptor.
    let held = unsafe { File::from_raw_fd(fd) };
    if identity(&held)? != identity(file)? {
        return Err(io::ErrorKind::InvalidData.into());
    }
    held.try_lock().map_err(io::Error::from)?;
    Ok(held)
}
pub fn sync_parent(parent: &File) -> io::Result<()> {
    parent.sync_all()
}
