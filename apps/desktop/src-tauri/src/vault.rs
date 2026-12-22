//! Only the OS dialog sees user input. The WebView never receives credential material.
use std::{ffi::c_void, ptr};
use tauri::WebviewWindow;
use xiuer_harness::sessions::Error;

unsafe extern "C" {
    fn xiuer_read(out: *mut u8, capacity: usize) -> i32;
    fn xiuer_prompt(parent: *mut c_void, remove: i32) -> i32;
}

#[derive(Clone, Copy)]
pub enum Vault {
    // Native smoke tests have no path to the developer's credential store.
    Disabled,
    System,
}

impl Vault {
    pub fn configured(self) -> Result<bool, Error> {
        if matches!(self, Self::Disabled) {
            return Ok(false);
        }
        // SAFETY: null requests a presence check without copying out the value.
        match unsafe { xiuer_read(ptr::null_mut(), 0) } {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(Error::Storage),
        }
    }

    pub fn key(self) -> Result<String, Error> {
        if matches!(self, Self::Disabled) {
            return Err(Error::Credentials);
        }
        let mut bytes = [0u8; 1024];
        // SAFETY: the OS wrappers copy fewer than capacity bytes and terminate with NUL.
        let status = unsafe { xiuer_read(bytes.as_mut_ptr(), bytes.len()) };
        let value = match status {
            0 => Err(Error::Credentials),
            1 => bytes
                .split(|b| *b == 0)
                .next()
                .filter(|key| !key.is_empty() && key.iter().all(u8::is_ascii_graphic))
                .and_then(|key| std::str::from_utf8(key).ok())
                .map(str::to_owned)
                .ok_or(Error::Storage),
            _ => Err(Error::Storage),
        };
        bytes.fill(0);
        value
    }

    pub fn prompt(self, window: &WebviewWindow, remove: bool) -> Result<Option<bool>, Error> {
        if matches!(self, Self::Disabled) {
            return Err(Error::Storage);
        }
        #[cfg(target_os = "macos")]
        let parent = window.ns_window().map_err(|_| Error::Unavailable)?;
        #[cfg(windows)]
        let parent = window.hwnd().map_err(|_| Error::Unavailable)?.0;
        // SAFETY: called synchronously on the UI thread with this window as the modal owner.
        match unsafe { xiuer_prompt(parent, remove.into()) } {
            0 => Ok(None),
            1 => Ok(Some(true)),
            2 => Ok(Some(false)),
            _ => Err(Error::Storage),
        }
    }
}
