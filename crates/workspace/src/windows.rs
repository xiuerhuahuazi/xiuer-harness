use std::{
    ffi::OsString,
    fs::{File, Metadata, OpenOptions},
    io,
    os::windows::{
        ffi::OsStringExt,
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::{Path, PathBuf},
};
use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS,
    FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ, FILE_SHARE_WRITE, GetFileInformationByHandle,
    GetFinalPathNameByHandleW,
};

pub fn link(meta: &Metadata) -> bool {
    meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

pub fn open(_: Option<&File>, path: &Path, dir: bool) -> io::Result<File> {
    // Pin every ancestor against rename/delete and never follow a junction at this component.
    let mut options = OpenOptions::new();
    if dir {
        options.access_mode(0);
    } else {
        options.read(true);
    }
    options
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
        .open(path)
}

pub fn identity(file: &File) -> io::Result<(String, u64)> {
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: file is open for the duration of this call and info is writable.
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok((
        format!(
            "{}:{}:{}:{}:{}",
            info.dwVolumeSerialNumber,
            info.nFileIndexHigh,
            info.nFileIndexLow,
            info.ftCreationTime.dwHighDateTime,
            info.ftCreationTime.dwLowDateTime
        ),
        info.nNumberOfLinks.into(),
    ))
}

pub fn actual(file: &File) -> io::Result<PathBuf> {
    let mut buf = vec![0u16; 32768];
    // SAFETY: file stays live. The buffer holds the supplied number of UTF-16 code units.
    let n = unsafe {
        GetFinalPathNameByHandleW(file.as_raw_handle(), buf.as_mut_ptr(), buf.len() as u32, 0)
    } as usize;
    if n == 0 || n >= buf.len() {
        return Err(io::Error::last_os_error());
    }
    Ok(OsString::from_wide(&buf[..n]).into())
}

pub fn local_drive(path: &Path) -> bool {
    use std::path::{Component, Prefix};
    use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;
    let Some(Component::Prefix(prefix)) = path.components().next() else {
        return false;
    };
    let (Prefix::Disk(letter) | Prefix::VerbatimDisk(letter)) = prefix.kind() else {
        return false;
    };
    let drive = [letter as u16, b':' as u16, b'\\' as u16, 0];
    const DRIVE_REMOVABLE: u32 = 2;
    const DRIVE_FIXED: u32 = 3;
    // SAFETY: drive is a NUL-terminated UTF-16 volume root.
    matches!(
        unsafe { GetDriveTypeW(drive.as_ptr()) },
        DRIVE_FIXED | DRIVE_REMOVABLE
    )
}

// The caller pins each parent directory without FILE_SHARE_DELETE.
pub fn stage(_: &File, path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .create_new(true)
        .read(true)
        .write(true)
        .share_mode(FILE_SHARE_READ)
        .open(path)
}

pub fn replace(_: &File, from: &Path, to: &Path) -> io::Result<()> {
    std::fs::rename(from, to)
}

pub fn discard(_: &File, path: &Path) -> io::Result<()> {
    std::fs::remove_file(path)
}

// Accept only local NTFS files with a single data stream. Compare the complete
// self-relative owner/group/DACL on the source and staged handles before writing.
pub fn access(file: &File) -> io::Result<Vec<u8>> {
    use std::ptr::null_mut;
    use windows_sys::Win32::{
        Security::{
            DACL_SECURITY_INFORMATION, GROUP_SECURITY_INFORMATION, GetKernelObjectSecurity,
            OWNER_SECURITY_INFORMATION,
        },
        Storage::FileSystem::{
            FILE_ATTRIBUTE_ARCHIVE, FILE_ATTRIBUTE_NORMAL, FileStreamInfo,
            GetFileInformationByHandleEx, GetVolumeInformationByHandleW,
        },
    };
    let handle = file.as_raw_handle();
    if file.metadata()?.file_attributes() & !(FILE_ATTRIBUTE_NORMAL | FILE_ATTRIBUTE_ARCHIVE) != 0 {
        return Err(io::ErrorKind::Unsupported.into());
    }
    let mut fs = [0u16; 32];
    // SAFETY: optional outputs are null. The filesystem name buffer is sized in WCHARs.
    if unsafe {
        GetVolumeInformationByHandleW(
            handle,
            null_mut(),
            0,
            null_mut(),
            null_mut(),
            null_mut(),
            fs.as_mut_ptr(),
            fs.len() as u32,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    if !fs.starts_with(&[78, 84, 70, 83, 0]) {
        // NTFS
        return Err(io::ErrorKind::Unsupported.into());
    }
    // FILE_STREAM_INFO starts with a DWORD offset. A second entry or a
    // response larger than this buffer is unsupported, including named streams.
    let mut streams = [0u64; 128];
    // SAFETY: the DWORD fields and the variable length stream name are 8-byte aligned.
    if unsafe {
        GetFileInformationByHandleEx(
            handle,
            FileStreamInfo,
            streams.as_mut_ptr().cast(),
            std::mem::size_of_val(&streams) as u32,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    if streams[0] as u32 != 0 {
        return Err(io::ErrorKind::Unsupported.into());
    }
    let flags = OWNER_SECURITY_INFORMATION | GROUP_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION;
    let mut needed = 0;
    // SAFETY: query size first. The second call writes at most needed bytes.
    unsafe {
        GetKernelObjectSecurity(handle, flags, null_mut(), 0, &mut needed);
    }
    if needed == 0 || needed > 131072 {
        return Err(io::ErrorKind::Unsupported.into());
    }
    let mut descriptor = vec![0u8; needed as usize];
    if unsafe {
        GetKernelObjectSecurity(
            handle,
            flags,
            descriptor.as_mut_ptr().cast(),
            needed,
            &mut needed,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    descriptor.truncate(needed as usize);
    Ok(descriptor)
}

pub fn pin(file: &File, _parent: &File, path: &Path) -> io::Result<File> {
    let held = OpenOptions::new()
        .read(true)
        .write(true)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    if identity(&held)? != identity(file)? {
        return Err(io::ErrorKind::InvalidData.into());
    }
    // Check byte-range locks and keep the writer/rename exclusion until replacement.
    held.try_lock().map_err(io::Error::from)?;
    held.unlock()?;
    Ok(held)
}

// Directories do not support FlushFileBuffers. The staged file was flushed
// before replacement and restart always observes the resulting directory entry.
pub fn sync_parent(_parent: &File) -> io::Result<()> {
    Ok(())
}
