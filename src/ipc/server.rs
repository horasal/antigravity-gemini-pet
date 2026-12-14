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
use windows::Win32::Foundation::{CloseHandle, ERROR_PIPE_CONNECTED, GetLastError, INVALID_HANDLE_VALUE};
#[cfg(windows)]
use windows::Win32::Storage::FileSystem::{PIPE_ACCESS_INBOUND, ReadFile};
#[cfg(windows)]
use windows::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_BYTE, PIPE_TYPE_BYTE,
    PIPE_WAIT,
};
#[cfg(windows)]
use windows::core::PCWSTR;

pub struct PipeServerGuard {
    stop: Arc<AtomicBool>,
    pipe_name: String,
    handle: Option<JoinHandle<()>>,
}

impl PipeServerGuard {
    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        // Poke the blocking ConnectNamedPipe with an empty connection so the thread exits promptly.
        let _ = crate::ipc::client::send_raw_line_to_pipe(&self.pipe_name, b"");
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
    let pipe_for_guard = pipe_owned.clone();
    let cb = Arc::new(on_event);

    let handle = thread::Builder::new()
        .name("ipc-pipe-server".into())
        .spawn(move || {
            #[cfg(windows)]
            run_windows_pipe_loop(&pipe_owned, &stop_bg, &cb);
        })
        .ok();

    PipeServerGuard {
        stop,
        pipe_name: pipe_for_guard,
        handle,
    }
}

#[cfg(windows)]
fn to_wide_null(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
}

#[cfg(windows)]
fn run_windows_pipe_loop<F>(pipe_name: &str, stop: &AtomicBool, on_event: &Arc<F>)
where
    F: Fn(HookPayload) + Send + Sync + 'static,
{
    let wide = to_wide_null(pipe_name);
    while !stop.load(Ordering::SeqCst) {
        unsafe {
            let pipe = CreateNamedPipeW(
                PCWSTR(wide.as_ptr()),
                PIPE_ACCESS_INBOUND,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT,
                8,
                0,
                16384,
                0,
                None,
            );
            if pipe == INVALID_HANDLE_VALUE {
                thread::sleep(std::time::Duration::from_millis(100));
                continue;
            }

            let connected = match ConnectNamedPipe(pipe, None) {
                Ok(()) => true,
                Err(_) => GetLastError() == ERROR_PIPE_CONNECTED,
            };

            if stop.load(Ordering::SeqCst) {
                let _ = DisconnectNamedPipe(pipe);
                let _ = CloseHandle(pipe);
                break;
            }

            if connected {
                let mut acc = Vec::with_capacity(2048);
                let mut buf = [0u8; 4096];
                loop {
                    let mut read_bytes = 0u32;
                    let ok = ReadFile(pipe, Some(&mut buf), Some(&mut read_bytes), None);
                    if read_bytes > 0 {
                        acc.extend_from_slice(&buf[..read_bytes as usize]);
                    }
                    if ok.is_err() || read_bytes == 0 {
                        break;
                    }
                }
                if !acc.is_empty() {
                    if let Ok(text) = std::str::from_utf8(&acc) {
                        for line in text.lines() {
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
            }

            let _ = DisconnectNamedPipe(pipe);
            let _ = CloseHandle(pipe);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hook::HookEventKind;
    use std::sync::mpsc;
    use std::time::Duration;

    #[test]
    fn named_pipe_roundtrip_and_fail_open() {
        let missing_pipe = format!(r"\\.\pipe\gemini-chan-missing-{}", std::process::id());
        let dummy = HookPayload::parse_json(r#"{"hookEventName":"SessionStart"}"#).unwrap();
        let delivered = crate::ipc::client::send_hook_event_to_pipe(&missing_pipe, &dummy).unwrap();
        assert!(!delivered, "missing pipe must fail open returning false");

        let pipe = format!(r"\\.\pipe\gemini-chan-test-{}", std::process::id());
        let (tx, rx) = mpsc::channel();
        let mut server = start_pipe_server_on(&pipe, move |ev| {
            let _ = tx.send(ev);
        });

        // Give pipe listener a brief moment to initialize
        thread::sleep(Duration::from_millis(40));

        let payload = HookPayload::parse_json(
            r#"{"hookEventName":"PreToolUse","conversationId":"abc","toolCall":{"id":"1","name":"run_command","args":{"CommandLine":"cargo test"}}}"#,
        )
        .unwrap();
        let ok = crate::ipc::client::send_hook_event_to_pipe(&pipe, &payload).unwrap();
        assert!(ok, "pipe write should succeed");

        let received = rx.recv_timeout(Duration::from_secs(2)).expect("receive event");
        assert_eq!(received.kind(), HookEventKind::PreToolUse);
        assert_eq!(received.conversation_id, "abc");
        server.stop();
    }
}
