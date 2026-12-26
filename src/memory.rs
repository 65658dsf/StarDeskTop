//! Budget resident CPU memory, including shared pages. This is process-local.
//! Reserve headroom for system page rounding. Do not poll or purge working sets.
use anyhow::{ensure, Result};
use windows::Win32::{
    Foundation::HANDLE,
    System::{Memory::*, Threading::GetCurrentProcess},
};

pub fn verify(process: HANDLE, ceiling: usize) -> Result<()> {
    let (mut min, mut max, mut flags) = (0, 0, 0);
    unsafe {
        GetProcessWorkingSetSizeEx(process, &mut min, &mut max, &mut flags).ok()?;
    }
    ensure!(
        flags & QUOTA_LIMITS_HARDWS_MAX_ENABLE.0 != 0 && max > 0 && max <= ceiling,
        "Windows 未启用工作集限制"
    );
    Ok(())
}

pub fn limit(bytes: usize) -> Result<()> {
    let process = unsafe { GetCurrentProcess() };
    unsafe {
        SetProcessWorkingSetSizeEx(
            process,
            256 * 1024,
            bytes & !4095,
            QUOTA_LIMITS_HARDWS_MAX_ENABLE | QUOTA_LIMITS_HARDWS_MIN_DISABLE,
        )?;
    }
    verify(process, bytes)
}
