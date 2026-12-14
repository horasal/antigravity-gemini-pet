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

/// Sends a HookPayload as a single UTF-8 JSON line to the daemon's Named Pipe.
/// Returns `Ok(true)` if delivered, `Ok(false)` if daemon is not listening (fail-open).
pub fn send_hook_event(payload: &HookPayload) -> Result<bool, String> {
    send_hook_event_to_pipe(DEFAULT_PIPE_NAME, payload)
}

pub fn send_hook_event_to_pipe(pipe_name: &str, payload: &HookPayload) -> Result<bool, String> {
    let mut line = serde_json::to_string(payload).map_err(|e| format!("serialize payload: {e}"))?;
    line.push('\n');
    send_raw_line_to_pipe(pipe_name, line.as_bytes())
}

#[cfg(windows)]
fn to_wide_null(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
}

#[cfg(windows)]
pub fn send_raw_line_to_pipe(pipe_name: &str, bytes: &[u8]) -> Result<bool, String> {
    let wide = to_wide_null(pipe_name);
    unsafe {
        let mut handle = CreateFileW(
            PCWSTR(wide.as_ptr()),
            GENERIC_WRITE.0,
            FILE_SHARE_NONE,
            None,
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL,
            None,
        );

        if let Err(err) = &handle {
            let code = GetLastError();
            if code == ERROR_FILE_NOT_FOUND {
                return Ok(false);
            }
            if code == ERROR_PIPE_BUSY {
                if WaitNamedPipeW(PCWSTR(wide.as_ptr()), 15).as_bool() {
                    handle = CreateFileW(
                        PCWSTR(wide.as_ptr()),
                        GENERIC_WRITE.0,
                        FILE_SHARE_NONE,
                        None,
                        OPEN_EXISTING,
                        FILE_ATTRIBUTE_NORMAL,
                        None,
                    );
                } else {
                    return Ok(false);
                }
            } else {
                return Err(format!("CreateFileW failed: {err}"));
            }
        }

        let handle = match handle {
            Ok(h) if h != INVALID_HANDLE_VALUE => h,
            Ok(_) => return Ok(false),
            Err(_) => return Ok(false),
        };

        let mut written = 0u32;
        let write_res = WriteFile(handle, Some(bytes), Some(&mut written), None);
        let _ = CloseHandle(handle);
        write_res.map_err(|e| format!("WriteFile failed: {e}"))?;
        Ok(true)
    }
}

#[cfg(not(windows))]
pub fn send_raw_line_to_pipe(_pipe_name: &str, _bytes: &[u8]) -> Result<bool, String> {
    Ok(false)
}
