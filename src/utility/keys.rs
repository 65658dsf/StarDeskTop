//! Windows reserves these shortcuts. Only install the filter while a user has opted
//! in. The hook thread never opens windows, reads the clipboard or does I/O.
use crate::{config::Utilities, native};
use anyhow::{Context, Result};
use std::{cell::Cell, sync::mpsc, thread};
use windows::Win32::{
    Foundation::*,
    System::{LibraryLoader::GetModuleHandleW, Threading::GetCurrentThreadId},
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

pub const CLIPBOARD: usize = 1;
pub const SNIP: usize = 2;
pub const VIDEO: usize = 4;
pub const PRINT: usize = 8;
const OWN_INPUT: usize = 0x5354444b;

fn mask(options: Utilities) -> usize {
    (usize::from(options.clipboard) * CLIPBOARD)
        | (usize::from(options.snip) * (SNIP | VIDEO | PRINT))
}

fn binding(key: VIRTUAL_KEY) -> usize {
    match key {
        VK_V => CLIPBOARD,
        VK_S => SNIP,
        VK_R => VIDEO,
        VK_SNAPSHOT => PRINT,
        _ => 0,
    }
}

fn chord(bit: usize, win: bool, shift: bool, ctrl: bool, alt: bool) -> bool {
    !ctrl
        && !alt
        && match bit {
            CLIPBOARD => win && !shift,
            SNIP | VIDEO => win && shift,
            PRINT => !win && !shift,
            _ => false,
        }
}

thread_local! {
    static TARGET: Cell<(usize, usize)> = const { Cell::new((0, 0)) };
    static HELD: Cell<usize> = const { Cell::new(0) };
}

pub fn input(key: VIRTUAL_KEY, up: bool) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: key,
                dwExtraInfo: OWN_INPUT,
                dwFlags: if up {
                    KEYEVENTF_KEYUP
                } else {
                    KEYBD_EVENT_FLAGS(0)
                },
                ..Default::default()
            },
        },
    }
}
pub fn pressed(key: VIRTUAL_KEY) -> bool {
    unsafe { GetAsyncKeyState(key.0 as i32) < 0 }
}

unsafe extern "system" fn filter(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let event = &*(l.0 as *const KBDLLHOOKSTRUCT);
        let bit = binding(VIRTUAL_KEY(event.vkCode as u16));
        // Remapped shortcuts should work too. Ignore only our own paste and
        // Start-menu suppression events, even if the user is still holding V.
        if bit != 0 && event.dwExtraInfo != OWN_INPUT {
            let held = HELD.get();
            if held & bit != 0 {
                if event.flags.contains(LLKHF_UP) {
                    HELD.set(held & !bit);
                }
                return LRESULT(1);
            }
            let (owner, enabled) = TARGET.get();
            if enabled & bit != 0
                && !event.flags.contains(LLKHF_UP)
                && chord(
                    bit,
                    pressed(VK_LWIN) || pressed(VK_RWIN),
                    pressed(VK_SHIFT),
                    pressed(VK_CONTROL),
                    pressed(VK_MENU),
                )
                && PostMessageW(
                    Some(HWND(owner as _)),
                    native::UTILITY_KEY,
                    WPARAM(bit),
                    LPARAM(0),
                )
                .is_ok()
            {
                HELD.set(held | bit);
                // Otherwise releasing Win by itself after swallowing V opens Start.
                if bit != PRINT {
                    let mask = VIRTUAL_KEY(0xe8); // unassigned virtual key
                    SendInput(
                        &[input(mask, false), input(mask, true)],
                        size_of::<INPUT>() as i32,
                    );
                }
                return LRESULT(1);
            }
        }
    }
    CallNextHookEx(None, code, w, l)
}

pub struct Filter {
    id: u32,
    worker: Option<thread::JoinHandle<()>>,
}
impl Filter {
    pub fn install(hwnd: HWND, options: Utilities) -> Result<Option<Self>> {
        let enabled = mask(options);
        if enabled == 0 || cfg!(test) {
            return Ok(None);
        }
        let owner = hwnd.0 as usize;
        let (tx, rx) = mpsc::sync_channel(1);
        let worker = thread::Builder::new()
            .name("shortcut-filter".into())
            .spawn(move || unsafe {
                let mut msg = MSG::default();
                let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
                TARGET.set((owner, enabled));
                let hook = match GetModuleHandleW(None).and_then(|m| {
                    SetWindowsHookExW(WH_KEYBOARD_LL, Some(filter), Some(m.into()), 0)
                }) {
                    Ok(h) => h,
                    Err(e) => {
                        let _ = tx.send(Err(e));
                        return;
                    }
                };
                if tx.send(Ok(GetCurrentThreadId())).is_ok() {
                    while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
                        DispatchMessageW(&msg);
                    }
                }
                let _ = UnhookWindowsHookEx(hook);
            })?;
        let id = rx.recv()?.context("无法接管 Windows 快捷键")?;
        Ok(Some(Self {
            id,
            worker: Some(worker),
        }))
    }
}
impl Drop for Filter {
    fn drop(&mut self) {
        // The hook has its own message queue. It never synchronously calls the manager.
        unsafe {
            if PostThreadMessageW(self.id, WM_QUIT, WPARAM(0), LPARAM(0)).is_ok() {
                if let Some(worker) = self.worker.take() {
                    let _ = worker.join();
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_windows_chords_only() {
        assert_eq!(mask(Utilities::default()), 0);
        assert_eq!(
            mask(Utilities {
                clipboard: true,
                ..Default::default()
            }),
            CLIPBOARD
        );
        assert_eq!(
            mask(Utilities {
                snip: true,
                ..Default::default()
            }),
            SNIP | VIDEO | PRINT
        );
        for key in [VK_S, VK_V, VK_R, VK_SNAPSHOT, VK_A] {
            for flags in 0..16 {
                let bit = binding(key);
                let accepted = chord(
                    bit,
                    flags & 1 != 0,
                    flags & 2 != 0,
                    flags & 4 != 0,
                    flags & 8 != 0,
                );
                assert_eq!(
                    if accepted { bit } else { 0 },
                    match (key, flags) {
                        (VK_V, 1) => CLIPBOARD,
                        (VK_S, 3) => SNIP,
                        (VK_R, 3) => VIDEO,
                        (VK_SNAPSHOT, 0) => PRINT,
                        _ => 0,
                    }
                );
            }
        }
    }
}
