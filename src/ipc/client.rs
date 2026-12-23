use crate::hook::HookPayload;
use crate::ipc::DEFAULT_PIPE_NAME;

#[cfg(windows)]
use std::ffi::OsStr;
#[cfg(windows)]
use std::os::windows::ffi::OsStrExt;
#[cfg(windows)]
use windows::Win32::Foundation::{
    CloseHandle, ERROR_FILE_NOT_FOUND, ERROR_PIPE_BUSY, GENERIC_WRITE, GetLastError,
    INVALID_HANDLE_VALUE,
};
#[cfg(windows)]
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_NONE, OPEN_EXISTING, WriteFile,
};
#[cfg(windows)]
use windows::Win32::System::Pipes::WaitNamedPipeW;
#[cfg(windows)]
use windows::core::PCWSTR;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SendOutcome {
    Delivered,
    Busy,
    NotListening,
}

/// Sends a HookPayload as a single UTF-8 JSON line to the daemon's Named Pipe.
pub fn send_hook_event(payload: &HookPayload) -> Result<SendOutcome, String> {
    send_hook_event_to_pipe(DEFAULT_PIPE_NAME, payload)
}

pub fn send_hook_event_to_pipe(pipe_name: &str, payload: &HookPayload) -> Result<SendOutcome, String> {
    let mut line = serde_json::to_string(payload).map_err(|e| format!("serialize payload: {e}"))?;
    line.push('\n');
    send_raw_line_to_pipe(pipe_name, line.as_bytes())
}

#[cfg(windows)]
fn to_wide_null(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
}

#[cfg(windows)]
pub fn send_raw_line_to_pipe(pipe_name: &str, bytes: &[u8]) -> Result<SendOutcome, String> {
    let wide = to_wide_null(pipe_name);
    unsafe {
        let mut handle = None;
        for attempt in 0..4 {
            match CreateFileW(
                PCWSTR(wide.as_ptr()),
                GENERIC_WRITE.0,
                FILE_SHARE_NONE,
                None,
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL,
                None,
            ) {
                Ok(h) if h != INVALID_HANDLE_VALUE => {
                    handle = Some(h);
                    break;
                }
                Ok(_) => return Ok(SendOutcome::NotListening),
                Err(err) => {
                    let code = GetLastError();
                    if code == ERROR_FILE_NOT_FOUND {
                        return Ok(SendOutcome::NotListening);
                    }
                    if code == ERROR_PIPE_BUSY {
                        if attempt < 3 {
                            let _ = WaitNamedPipeW(PCWSTR(wide.as_ptr()), 50);
                            std::thread::sleep(std::time::Duration::from_millis(15));
                            continue;
                        }
                        return Ok(SendOutcome::Busy);
                    }
                    return Err(format!("CreateFileW failed: {err}"));
                }
            }
        }

        let Some(handle) = handle else {
            return Ok(SendOutcome::Busy);
        };

        let mut written = 0u32;
        let write_res = WriteFile(handle, Some(bytes), Some(&mut written), None);
        let _ = CloseHandle(handle);
        write_res.map_err(|e| format!("WriteFile failed: {e}"))?;
        Ok(SendOutcome::Delivered)
    }
}

#[cfg(not(windows))]
pub fn send_raw_line_to_pipe(_pipe_name: &str, _bytes: &[u8]) -> Result<SendOutcome, String> {
    Ok(SendOutcome::NotListening)
}
