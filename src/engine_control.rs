//! A manager normally owns the engine's stdin. Only an explicit keep
//! request can replace it with a one-use, local, inbound command pipe.
//! A crash before the final commit still closes the engine.
use anyhow::{ensure, Result};
use std::{
    fs::File,
    io::Read,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    sync::mpsc::Sender,
};
use windows::{
    core::HSTRING,
    Win32::{
        Foundation::*,
        Storage::FileSystem::*,
        System::{Pipes::*, Threading::*},
    },
};

pub fn names(key: &str) -> Result<(String, HSTRING)> {
    ensure!(
        key.len() == 32 && key.bytes().all(|c| c.is_ascii_hexdigit()),
        "无效的壁纸会话"
    );
    Ok((
        format!(r"\\.\pipe\StarDesk-{key}"),
        HSTRING::from(format!(r"Local\StarDesk-Ready-{key}")),
    ))
}

fn prepare(key: &[u8; 32]) -> Result<File> {
    let (pipe, ready) = names(std::str::from_utf8(key)?)?;
    unsafe {
        let signal = OpenEventW(EVENT_MODIFY_STATE, false, &ready)?;
        let _event = OwnedHandle::from_raw_handle(signal.0);
        let server = CreateNamedPipeW(
            &HSTRING::from(pipe),
            PIPE_ACCESS_INBOUND | FILE_FLAG_FIRST_PIPE_INSTANCE,
            PIPE_TYPE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            1,
            0,
            256,
            0,
            None,
        );
        if server.is_invalid() {
            return Err(windows::core::Error::from_thread().into());
        }
        let file = File::from_raw_handle(server.0);
        SetEvent(signal)?;
        Ok(file)
    }
}

pub fn listen(mut input: Box<dyn Read>, tx: Sender<u8>) {
    let mut cmd = [0u8; 1];
    let mut pending = None;
    while input.read_exact(&mut cmd).is_ok() {
        match cmd[0] {
            b'k' => {
                let mut key = [0u8; 32];
                if input.read_exact(&mut key).is_err() {
                    break;
                }
                pending = prepare(&key).ok();
            }
            b'c' => pending = None,
            b'd' => {
                let Some(server) = pending.take() else { break };
                drop(input);
                let result = unsafe { ConnectNamedPipe(HANDLE(server.as_raw_handle()), None) };
                if result.is_err_and(|e| e.code() != ERROR_PIPE_CONNECTED.to_hresult()) {
                    break;
                }
                input = Box::new(server);
            }
            b'q' => break,
            byte => {
                if tx.send(byte).is_err() {
                    return;
                }
            }
        }
    }
    let _ = tx.send(b'q');
}
