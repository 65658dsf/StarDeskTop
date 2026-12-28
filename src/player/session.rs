//! An explicit handoff keeps the existing decoder and playback position alive.
//! A PID alone is never an authority to send a command or end a process.
use crate::engine_control::names;
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, OpenOptions},
    io::Write,
    os::windows::{
        fs::OpenOptionsExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::Path,
    process::Child,
    time::{Duration, Instant},
};
use windows::{
    core::GUID,
    Win32::{
        Foundation::*,
        Storage::FileSystem::{SECURITY_IDENTIFICATION, SECURITY_SQOS_PRESENT},
        System::{Pipes::GetNamedPipeServerProcessId, Threading::*},
    },
};

#[derive(Serialize, Deserialize)]
pub(super) struct Ticket {
    key: String,
    pid: u32,
    created: u64,
    pub fingerprint: u64,
    pub direct: bool,
    pub paused: bool,
}

pub(super) struct Handoff {
    ticket: Ticket,
    ready: OwnedHandle,
    started: Instant,
}

impl Handoff {
    pub fn ready(&self) -> Result<bool> {
        let state = unsafe { WaitForSingleObject(HANDLE(self.ready.as_raw_handle()), 0) };
        if state == WAIT_OBJECT_0 {
            return Ok(true);
        }
        ensure!(
            state == WAIT_TIMEOUT && self.started.elapsed() < Duration::from_secs(2),
            "壁纸引擎未响应，请确认两个程序版本一致，或选择同时结束"
        );
        Ok(false)
    }
}

pub(super) enum Session {
    Child(Child),
    Attached {
        process: OwnedHandle,
        input: File,
        pid: u32,
    },
}

fn creation_time(handle: HANDLE) -> Result<u64> {
    let mut created = FILETIME::default();
    unsafe {
        GetProcessTimes(
            handle,
            &mut created,
            &mut FILETIME::default(),
            &mut FILETIME::default(),
            &mut FILETIME::default(),
        )?;
    }
    Ok((u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime))
}

impl Session {
    fn handle(&self) -> HANDLE {
        HANDLE(match self {
            Self::Child(child) => child.as_raw_handle(),
            Self::Attached { process, .. } => process.as_raw_handle(),
        })
    }
    pub fn id(&self) -> u32 {
        match self {
            Self::Child(child) => child.id(),
            Self::Attached { pid, .. } => *pid,
        }
    }
    pub fn send(&mut self, bytes: &[u8]) -> Result<()> {
        let writer: &mut dyn Write = match self {
            Self::Child(child) => child.stdin.as_mut().context("壁纸引擎已断开")?,
            Self::Attached { input, .. } => input,
        };
        writer.write_all(bytes).context("无法向壁纸引擎发送指令")
    }
    pub fn running(&self) -> bool {
        unsafe { WaitForSingleObject(self.handle(), 0) == WAIT_TIMEOUT }
    }
    pub fn wait_for_stop(&mut self) {
        if unsafe { WaitForSingleObject(self.handle(), 900) } == WAIT_TIMEOUT {
            // Never terminate a process found through a saved PID.
            if let Self::Child(child) = self {
                let _ = child.kill();
                let _ = child.wait();
            }
        }
    }
    pub fn prepare(&mut self, fingerprint: u64, direct: bool, paused: bool) -> Result<Handoff> {
        let key = format!("{:032x}", GUID::new()?.to_u128());
        let (_, name) = names(&key)?;
        let ready =
            unsafe { OwnedHandle::from_raw_handle(CreateEventW(None, true, false, &name)?.0) };
        let ticket = Ticket {
            key,
            pid: self.id(),
            created: creation_time(self.handle())?,
            fingerprint,
            direct,
            paused,
        };
        self.send(format!("k{}", ticket.key).as_bytes())?;
        Ok(Handoff {
            ticket,
            ready,
            started: Instant::now(),
        })
    }
    pub fn commit(&mut self, pending: &Handoff, dir: &Path) -> Result<()> {
        let marker = dir.join("retained.json");
        let tmp = dir.join("retained.next");
        fs::write(&tmp, serde_json::to_vec(&pending.ticket)?)?;
        fs::rename(tmp, &marker)?;
        if let Err(e) = self.send(b"d") {
            let _ = fs::remove_file(marker);
            return Err(e);
        }
        Ok(())
    }
    pub fn resume(dir: &Path) -> Result<Option<(Self, Ticket)>> {
        let marker = dir.join("retained.json");
        if !marker.try_exists()? {
            return Ok(None);
        }
        let bytes = fs::read(&marker)?;
        let Ok(ticket) = serde_json::from_slice::<Ticket>(&bytes) else {
            fs::remove_file(marker)?;
            return Ok(None);
        };
        let pid = ticket.pid;
        let process = unsafe {
            match OpenProcess(
                PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
                false,
                pid,
            ) {
                Ok(handle) => OwnedHandle::from_raw_handle(handle.0),
                Err(e) if e.code() == ERROR_INVALID_PARAMETER.to_hresult() => {
                    fs::remove_file(marker)?;
                    return Ok(None);
                }
                Err(e) => {
                    return Err(e).context("无法访问保留的壁纸引擎，请使用原来的权限打开 StarDesk")
                }
            }
        };
        let handle = HANDLE(process.as_raw_handle());
        if unsafe { WaitForSingleObject(handle, 0) } != WAIT_TIMEOUT
            || creation_time(handle)? != ticket.created
        {
            fs::remove_file(marker)?;
            return Ok(None);
        }
        let (name, _) = names(&ticket.key)?;
        let input = OpenOptions::new()
            .write(true)
            .custom_flags((SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION).0)
            .open(name)
            .context("无法连接保留的壁纸引擎，请使用原来的权限打开 StarDesk")?;
        let mut server = 0;
        unsafe {
            GetNamedPipeServerProcessId(HANDLE(input.as_raw_handle()), &mut server)?;
        }
        ensure!(server == pid, "无法确认壁纸引擎身份");
        fs::remove_file(marker)?;
        Ok(Some((
            Self::Attached {
                process,
                input,
                pid,
            },
            ticket,
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        process::{Command, Stdio},
        sync::mpsc,
    };

    #[test]
    #[ignore = "stdin peer for the handoff test"]
    fn command_peer() {
        let (tx, rx) = mpsc::channel();
        crate::engine_control::listen(Box::new(std::io::stdin().lock()), move |b| {
            tx.send(b).is_ok()
        });
        assert_eq!(rx.into_iter().collect::<Vec<_>>(), b"prq");
    }

    #[test]
    fn keep_reconnect_cancel_and_stop() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("stardesk-{:032x}", GUID::new()?.to_u128()));
        fs::create_dir(&dir)?;
        let child = Command::new(std::env::current_exe()?)
            .args([
                "--ignored",
                "--exact",
                "player::session::tests::command_peer",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()?;
        let original = child.id();
        let mut controller = Session::Child(child);
        let mut original_process = None;
        for (pause, command) in [(true, b'p'), (false, b'r')] {
            controller.send(&[command])?;
            let mut pending = controller.prepare(123, true, pause)?;
            if pause {
                controller.send(b"c")?;
                pending = controller.prepare(123, true, pause)?;
            }
            while !pending.ready()? {
                std::thread::sleep(Duration::from_millis(2));
            }
            controller.commit(&pending, &dir)?;
            match controller {
                Session::Child(mut process) => {
                    process.stdin.take();
                    original_process = Some(process);
                }
                Session::Attached { .. } => drop(controller),
            }
            let Some((resumed, ticket)) = Session::resume(&dir)? else {
                anyhow::bail!("missing player")
            };
            ensure!(
                resumed.id() == original && ticket.paused == pause && ticket.fingerprint == 123
            );
            ensure!(Session::resume(&dir)?.is_none());
            controller = resumed;
        }
        controller.send(b"q")?;
        controller.wait_for_stop();
        ensure!(!controller.running() && original_process.unwrap().wait()?.success());
        fs::remove_dir(dir)?;
        Ok(())
    }
}
