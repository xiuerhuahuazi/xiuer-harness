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
