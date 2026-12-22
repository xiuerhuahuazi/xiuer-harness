use xiuer_harness::network::{Problem, Route};

unsafe extern "C" {
    fn xiuer_proxy(server: *mut u16, exceptions: *mut u16, capacity: usize) -> i32;
}

pub(crate) fn system() -> Result<Route, Problem> {
    let mut server = [0; 4096];
    let mut exceptions = [0; 4096];
    // SAFETY: both native functions use this size in UTF-16 units, write only
    // within these zeroed buffers and never retain either pointer.
    let status = unsafe { xiuer_proxy(server.as_mut_ptr(), exceptions.as_mut_ptr(), server.len()) };
    decode(status, &server, &exceptions)
}

fn decode(status: i32, server: &[u16], exceptions: &[u16]) -> Result<Route, Problem> {
    fn read(data: &[u16]) -> Result<String, Problem> {
        let end = data
            .iter()
            .position(|&c| c == 0)
            .ok_or(Problem::Unsupported)?;
        String::from_utf16(&data[..end]).map_err(|_| Problem::Unsupported)
    }
    match status {
        0 => Ok(Route::direct()),
        1 => Route::manual(&read(server)?, &read(exceptions)?),
        2 => Err(Problem::Automatic),
        3 => Err(Problem::Unsupported),
        _ => Err(Problem::Unavailable),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a22_application_override_leaves_the_native_route_unchanged() {
        let original = system();
        let book = xiuer_harness::sessions::Sessions::default().with_system_proxy(system);
        let report = || serde_json::to_value(book.diagnostics(None).unwrap()).unwrap();
        let before = report();
        book.set_proxy(Some("127.0.0.1:8181")).unwrap();
        assert_eq!(report()["onlineSource"], "application");
        // Compare in memory. Never print the host's proxy address, even on failure.
        assert!(system() == original);
        book.set_proxy(None).unwrap();
        assert!(system() == original);
        assert!(report() == before);
    }

    #[test]
    fn a22_system_reader_never_truncates_configuration() {
        let windows: Vec<u16> = "http=unused:1000;https=localhost:9000\0"
            .encode_utf16()
            .collect();
        assert!(decode(1, &windows, &[0]).is_ok());
        assert!(decode(1, &windows[..windows.len() - 1], &[0]).is_err());
        assert!(matches!(decode(2, &[], &[]), Err(Problem::Automatic)));
        assert!(matches!(decode(-1, &[], &[]), Err(Problem::Unavailable)));
        assert!(matches!(
            decode(1, &[0xd800, 0], &[0]),
            Err(Problem::Unsupported)
        ));
    }
}
