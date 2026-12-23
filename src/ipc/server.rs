use crate::hook::HookPayload;
use crate::ipc::DEFAULT_PIPE_NAME;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};

#[cfg(windows)]
use std::ffi::OsStr;
#[cfg(windows)]
use std::os::windows::ffi::OsStrExt;
#[cfg(windows)]
use windows::Win32::Foundation::{
    CloseHandle, ERROR_BROKEN_PIPE, ERROR_IO_PENDING, ERROR_PIPE_CONNECTED, GetLastError, HANDLE,
    INVALID_HANDLE_VALUE, WAIT_OBJECT_0, WAIT_TIMEOUT,
};
#[cfg(windows)]
use windows::Win32::Storage::FileSystem::{FILE_FLAG_OVERLAPPED, PIPE_ACCESS_INBOUND, ReadFile};
#[cfg(windows)]
use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
#[cfg(windows)]
use windows::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_BYTE, PIPE_TYPE_BYTE,
    PIPE_WAIT,
};
#[cfg(windows)]
use windows::Win32::System::Threading::{CreateEventW, ResetEvent, SetEvent, WaitForMultipleObjects};
#[cfg(windows)]
use windows::core::PCWSTR;

const MAX_PAYLOAD_BYTES: usize = 256 * 1024;
const READ_TIMEOUT_MS: u32 = 500;

#[cfg(windows)]
struct SendHandle(HANDLE);

#[cfg(windows)]
unsafe impl Send for SendHandle {}
#[cfg(windows)]
unsafe impl Sync for SendHandle {}

#[cfg(windows)]
impl Drop for SendHandle {
    fn drop(&mut self) {
        unsafe {
            if !self.0.is_invalid() {
                let _ = CloseHandle(self.0);
            }
        }
    }
}

pub struct PipeServerGuard {
    stop: Arc<AtomicBool>,
    #[cfg(windows)]
    stop_event: Option<Arc<SendHandle>>,
    handle: Option<JoinHandle<()>>,
}

impl PipeServerGuard {
    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        #[cfg(windows)]
        if let Some(ev) = &self.stop_event {
            unsafe {
                let _ = SetEvent(ev.0);
            }
        }
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

impl Drop for PipeServerGuard {
    fn drop(&mut self) {
        self.stop();
    }
}

pub fn start_pipe_server<F>(on_event: F) -> PipeServerGuard
where
    F: Fn(HookPayload) + Send + Sync + 'static,
{
    start_pipe_server_on(DEFAULT_PIPE_NAME, on_event)
}

pub fn start_pipe_server_on<F>(pipe_name: &str, on_event: F) -> PipeServerGuard
where
    F: Fn(HookPayload) + Send + Sync + 'static,
{
    let stop = Arc::new(AtomicBool::new(false));
    let stop_bg = Arc::clone(&stop);
    let pipe_owned = pipe_name.to_string();
    let cb = Arc::new(on_event);

    #[cfg(windows)]
    let stop_event = unsafe {
        CreateEventW(None, true, false, None)
            .ok()
            .map(|h| Arc::new(SendHandle(h)))
    };
    #[cfg(windows)]
    let stop_event_bg = stop_event.clone();

    let handle = thread::Builder::new()
        .name("ipc-pipe-server".into())
        .spawn(move || {
            #[cfg(windows)]
            if let Some(se) = stop_event_bg {
                run_windows_pipe_loop(&pipe_owned, &stop_bg, se.0, &cb);
            }
        })
        .ok();

    PipeServerGuard {
        stop,
        #[cfg(windows)]
        stop_event,
        handle,
    }
}

#[cfg(windows)]
fn to_wide_null(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
}

#[cfg(windows)]
fn run_windows_pipe_loop<F>(
    pipe_name: &str,
    stop: &AtomicBool,
    stop_event: HANDLE,
    on_event: &Arc<F>,
) where
    F: Fn(HookPayload) + Send + Sync + 'static,
{
    let wide = to_wide_null(pipe_name);
    let Ok(io_event) = (unsafe { CreateEventW(None, true, false, None) }) else {
        return;
    };
    let _io_guard = SendHandle(io_event);

    let mut pipe_opt: Option<HANDLE> = None;

    while !stop.load(Ordering::SeqCst) {
        unsafe {
            let pipe = match pipe_opt {
                Some(existing) => existing,
                None => {
                    let p = CreateNamedPipeW(
                        PCWSTR(wide.as_ptr()),
                        PIPE_ACCESS_INBOUND | FILE_FLAG_OVERLAPPED,
                        PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT,
                        8,
                        0,
                        16384,
                        0,
                        None,
                    );
                    if p == INVALID_HANDLE_VALUE {
                        thread::sleep(std::time::Duration::from_millis(100));
                        continue;
                    }
                    pipe_opt = Some(p);
                    p
                }
            };

            let _ = ResetEvent(io_event);
            let mut ov = OVERLAPPED::default();
            ov.hEvent = io_event;

            let mut fatal_pipe_err = false;
            let connected = match ConnectNamedPipe(pipe, Some(&mut ov)) {
                Ok(()) => true,
                Err(_) => match GetLastError() {
                    ERROR_PIPE_CONNECTED => true,
                    ERROR_IO_PENDING => {
                        let handles = [stop_event, io_event];
                        let w = WaitForMultipleObjects(&handles, false, u32::MAX);
                        if w == WAIT_OBJECT_0 {
                            let _ = CancelIoEx(pipe, Some(&ov));
                            let mut transferred = 0u32;
                            let _ = GetOverlappedResult(pipe, &ov, &mut transferred, true);
                            break;
                        }
                        if w.0 == WAIT_OBJECT_0.0 + 1 {
                            let mut transferred = 0u32;
                            GetOverlappedResult(pipe, &ov, &mut transferred, false).is_ok()
                        } else {
                            let _ = CancelIoEx(pipe, Some(&ov));
                            let mut transferred = 0u32;
                            let _ = GetOverlappedResult(pipe, &ov, &mut transferred, true);
                            fatal_pipe_err = true;
                            false
                        }
                    }
                    _ => {
                        fatal_pipe_err = true;
                        false
                    }
                },
            };

            if stop.load(Ordering::SeqCst) {
                break;
            }

            if connected {
                let deadline =
                    std::time::Instant::now() + std::time::Duration::from_millis(READ_TIMEOUT_MS as u64);
                let mut acc = Vec::with_capacity(2048);
                let mut buf = [0u8; 4096];
                while !stop.load(Ordering::SeqCst) && acc.len() < MAX_PAYLOAD_BYTES {
                    let now = std::time::Instant::now();
                    if now >= deadline {
                        break;
                    }
                    let remaining_ms = deadline
                        .saturating_duration_since(now)
                        .as_millis()
                        .clamp(1, READ_TIMEOUT_MS as u128) as u32;

                    let _ = ResetEvent(io_event);
                    let mut read_ov = OVERLAPPED::default();
                    read_ov.hEvent = io_event;
                    // Win32 overlapped ReadFile requires lpNumberOfBytesRead = NULL; retrieve count via GetOverlappedResult.
                    let ok = ReadFile(pipe, Some(&mut buf), None, Some(&mut read_ov));
                    let got = match ok {
                        Ok(()) => {
                            let mut transferred = 0u32;
                            if GetOverlappedResult(pipe, &read_ov, &mut transferred, false).is_ok() {
                                transferred as usize
                            } else {
                                0
                            }
                        }
                        Err(_) => match GetLastError() {
                            ERROR_IO_PENDING => {
                                let handles = [stop_event, io_event];
                                let w = WaitForMultipleObjects(&handles, false, remaining_ms);
                                if w.0 == WAIT_OBJECT_0.0 + 1 {
                                    let mut transferred = 0u32;
                                    if GetOverlappedResult(pipe, &read_ov, &mut transferred, false)
                                        .is_ok()
                                    {
                                        transferred as usize
                                    } else {
                                        0
                                    }
                                } else {
                                    let _ = CancelIoEx(pipe, Some(&read_ov));
                                    let mut transferred = 0u32;
                                    let _ =
                                        GetOverlappedResult(pipe, &read_ov, &mut transferred, true);
                                    if w == WAIT_TIMEOUT || w == WAIT_OBJECT_0 {
                                        break;
                                    }
                                    0
                                }
                            }
                            ERROR_BROKEN_PIPE => 0,
                            _ => 0,
                        },
                    };
                    if got == 0 {
                        break;
                    }
                    let slice = &buf[..got];
                    let cap = MAX_PAYLOAD_BYTES.saturating_sub(acc.len());
                    if cap == 0 {
                        break;
                    }
                    let take = got.min(cap);
                    acc.extend_from_slice(&slice[..take]);
                    if acc.len() >= MAX_PAYLOAD_BYTES {
                        break;
                    }
                }
                if !stop.load(Ordering::SeqCst) && !acc.is_empty() {
                    for raw_line in acc.split(|&b| b == b'\n') {
                        if stop.load(Ordering::SeqCst) {
                            break;
                        }
                        let Ok(line) = std::str::from_utf8(raw_line) else {
                            continue;
                        };
                        let trimmed = line.trim();
                        if trimmed.is_empty() {
                            continue;
                        }
                        if let Ok(payload) = HookPayload::parse_json(trimmed) {
                            on_event(payload);
                        }
                    }
                }
            }

            let _ = DisconnectNamedPipe(pipe);
            if fatal_pipe_err {
                let _ = CloseHandle(pipe);
                pipe_opt = None;
            }
        }
    }

    if let Some(pipe) = pipe_opt.take() {
        unsafe {
            let _ = DisconnectNamedPipe(pipe);
            let _ = CloseHandle(pipe);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hook::HookEventKind;
    use crate::ipc::client::SendOutcome;
    use std::sync::mpsc;
    use std::time::Duration;

    #[test]
    fn named_pipe_roundtrip_and_fail_open() {
        let missing_pipe = format!(r"\\.\pipe\gemini-chan-missing-{}", std::process::id());
        let dummy = HookPayload::parse_json(r#"{"hookEventName":"SessionStart"}"#).unwrap();
        let outcome = crate::ipc::client::send_hook_event_to_pipe(&missing_pipe, &dummy).unwrap();
        assert_eq!(outcome, SendOutcome::NotListening, "missing pipe must return NotListening");

        let pipe = format!(r"\\.\pipe\gemini-chan-test-{}", std::process::id());
        let (tx, rx) = mpsc::channel();
        let mut server = start_pipe_server_on(&pipe, move |ev| {
            let _ = tx.send(ev);
        });

        thread::sleep(Duration::from_millis(40));

        let payload = HookPayload::parse_json(
            r#"{"hookEventName":"PreToolUse","conversationId":"abc","toolCall":{"id":"1","name":"run_command","args":{"CommandLine":"cargo test"}}}"#,
        )
        .unwrap();
        let ok = crate::ipc::client::send_hook_event_to_pipe(&pipe, &payload).unwrap();
        assert_eq!(ok, SendOutcome::Delivered, "pipe write should succeed");

        let received = rx.recv_timeout(Duration::from_secs(2)).expect("receive event");
        assert_eq!(received.kind(), HookEventKind::PreToolUse);
        assert_eq!(received.conversation_id, "abc");
        server.stop();
    }

    #[test]
    fn overlapped_pipe_tolerates_stalled_partial_client_and_stops_cleanly() {
        use std::io::Write;
        use std::os::windows::ffi::OsStrExt;
        use windows::Win32::Foundation::GENERIC_WRITE;
        use windows::Win32::Storage::FileSystem::{
            CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_NONE, OPEN_EXISTING,
        };
        use windows::core::PCWSTR;

        let pipe = format!(r"\\.\pipe\gemini-chan-stall-{}", std::process::id());
        let (tx, rx) = mpsc::channel();
        let mut server = start_pipe_server_on(&pipe, move |ev| {
            let _ = tx.send(ev);
        });
        thread::sleep(Duration::from_millis(40));

        // Open a partial writer that sends incomplete JSON without newline, then holds handle open
        let wide: Vec<u16> = std::ffi::OsStr::new(&pipe)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let handle = unsafe {
            CreateFileW(
                PCWSTR(wide.as_ptr()),
                GENERIC_WRITE.0,
                FILE_SHARE_NONE,
                None,
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL,
                None,
            )
            .expect("open partial pipe client")
        };
        let mut written = 0u32;
        let partial = br#"{"hookEventName":"SessionStart""#;
        let _ = unsafe {
            windows::Win32::Storage::FileSystem::WriteFile(
                handle,
                Some(partial),
                Some(&mut written),
                None,
            )
        };
        // Stop while client is still connected without closing or sending newline
        server.stop();
        unsafe {
            let _ = CloseHandle(handle);
        }
        assert!(rx.try_recv().is_err(), "truncated payload must not emit event");
        let _ = std::io::sink().flush();
    }

    #[test]
    fn persistent_pipe_handles_multi_line_chunk_and_consecutive_clients() {
        let pipe = format!(r"\\.\pipe\gemini-chan-multi-{}", std::process::id());
        let (tx, rx) = mpsc::channel();
        let mut server = start_pipe_server_on(&pipe, move |ev| {
            let _ = tx.send(ev);
        });
        thread::sleep(Duration::from_millis(40));

        let batch = b"{\"hookEventName\":\"SessionStart\",\"conversationId\":\"s1\"}\n{\"hookEventName\":\"Stop\",\"conversationId\":\"s1\"}\n";
        assert_eq!(
            crate::ipc::client::send_raw_line_to_pipe(&pipe, batch).unwrap(),
            SendOutcome::Delivered
        );
        let e1 = rx.recv_timeout(Duration::from_secs(2)).expect("first line");
        let e2 = rx.recv_timeout(Duration::from_secs(2)).expect("second line");
        assert_eq!(e1.kind(), HookEventKind::SessionStart);
        assert_eq!(e2.kind(), HookEventKind::Stop);

        let second = HookPayload::parse_json(r#"{"hookEventName":"PreInvocation","conversationId":"s2"}"#).unwrap();
        assert_eq!(
            crate::ipc::client::send_hook_event_to_pipe(&pipe, &second).unwrap(),
            SendOutcome::Delivered
        );
        let e3 = rx.recv_timeout(Duration::from_secs(2)).expect("consecutive client");
        assert_eq!(e3.kind(), HookEventKind::PreInvocation);
        assert_eq!(e3.conversation_id, "s2");

        // >4096-byte batch where line 1 ends with '\n' right at byte 4096, plus invalid UTF-8 tail
        let mut big_batch = Vec::new();
        let prefix = r#"{"hookEventName":"SessionStart","conversationId":""#;
        let suffix = "\"}\n";
        let pad_len = 4096 - prefix.len() - suffix.len();
        big_batch.extend_from_slice(prefix.as_bytes());
        big_batch.resize(big_batch.len() + pad_len, b'a');
        big_batch.extend_from_slice(suffix.as_bytes());
        assert_eq!(big_batch.len(), 4096);
        big_batch.extend_from_slice(br#"{"hookEventName":"Stop","conversationId":"after-4096"}"#);
        big_batch.push(b'\n');
        big_batch.extend_from_slice(&[0xE4, 0xB8, b'\n']);
        assert_eq!(
            crate::ipc::client::send_raw_line_to_pipe(&pipe, &big_batch).unwrap(),
            SendOutcome::Delivered
        );
        let b1 = rx.recv_timeout(Duration::from_secs(2)).expect("line ending at byte 4096");
        let b2 = rx.recv_timeout(Duration::from_secs(2)).expect("line after byte 4096");
        assert_eq!(b1.kind(), HookEventKind::SessionStart);
        assert_eq!(b2.kind(), HookEventKind::Stop);
        assert_eq!(b2.conversation_id, "after-4096");
        server.stop();
    }
}
