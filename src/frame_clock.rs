//! Sleep until the next sample or window message, without changing the system timer resolution.
use std::{
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    time::Duration,
};
use windows::Win32::{
    Foundation::HANDLE,
    System::Threading::{
        CreateWaitableTimerExW, SetWaitableTimer, CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
        TIMER_ALL_ACCESS,
    },
    UI::WindowsAndMessaging::{MsgWaitForMultipleObjectsEx, MWMO_INPUTAVAILABLE, QS_ALLINPUT},
};

pub struct FrameClock(Option<OwnedHandle>);

impl FrameClock {
    pub fn new() -> Self {
        let timer = unsafe {
            CreateWaitableTimerExW(
                None,
                None,
                CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
                TIMER_ALL_ACCESS.0,
            )
            .ok()
            .map(|h| OwnedHandle::from_raw_handle(h.0))
        };
        Self(timer)
    }

    pub fn wait(&self, delay: Duration) {
        if delay.is_zero() {
            return;
        }
        // MsgWait's millisecond timeout can span a whole extra scheduler tick.
        // Only arm the precise one-shot for short deadlines. The idle/paused
        // path still sleeps on the message queue with a coarse timeout.
        let ms = delay
            .as_nanos()
            .div_ceil(1_000_000)
            .min(u128::from(u32::MAX)) as u32;
        unsafe {
            if let Some(timer) = self.0.as_ref().filter(|_| ms <= 50) {
                let handle = HANDLE(timer.as_raw_handle());
                let due = -(delay.as_nanos().div_ceil(100) as i64);
                if SetWaitableTimer(handle, &due, 0, None, None, false).is_ok() {
                    let _ = MsgWaitForMultipleObjectsEx(
                        Some(&[handle]),
                        ms + 16,
                        QS_ALLINPUT,
                        MWMO_INPUTAVAILABLE,
                    );
                    return;
                }
            }
            let _ = MsgWaitForMultipleObjectsEx(None, ms, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
        }
    }
}
