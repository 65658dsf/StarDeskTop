//! Pause only this user's Windows history. Never clear the current clipboard,
//! enumerate its history, change sync, or write machine-wide policy.
use crate::config;
use anyhow::{ensure, Context, Result};
use std::{
    fs,
    path::{Path, PathBuf},
};
use windows::{
    core::{w, HSTRING},
    Win32::{Foundation::*, System::Registry::*},
};

const MARKER: &str = "clipboard-history.restore";
const ENABLED: &[u8] = b"EnableClipboardHistory=1";

pub(super) struct WindowsHistory {
    path: HSTRING,
    marker: Option<PathBuf>,
}

impl Default for WindowsHistory {
    fn default() -> Self {
        #[cfg(not(test))]
        let path = HSTRING::from(r"Software\Microsoft\Clipboard");
        #[cfg(test)]
        let path = HSTRING::from(format!(
            r"Software\StarDesk-HistoryTest-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        Self { path, marker: None }
    }
}

impl WindowsHistory {
    fn read(&self) -> Result<Option<u32>> {
        let mut value = 0u32;
        let mut size = size_of::<u32>() as u32;
        let result = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                &self.path,
                w!("EnableClipboardHistory"),
                RRF_RT_REG_DWORD,
                None,
                Some((&mut value as *mut u32).cast()),
                Some(&mut size),
            )
        };
        if matches!(result, ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND) {
            return Ok(None);
        }
        result.ok().context("无法读取 Windows 剪贴板历史设置")?;
        ensure!(size == 4 && value <= 1, "Windows 剪贴板历史设置格式异常");
        Ok(Some(value))
    }

    fn write(&self, value: u32) -> Result<()> {
        unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                &self.path,
                w!("EnableClipboardHistory"),
                REG_DWORD.0,
                Some(value.to_le_bytes().as_ptr().cast()),
                4,
            )
            .ok()
            .context("无法更改 Windows 剪贴板历史设置")
        }
    }

    pub(super) fn configure(&mut self, data: &Path, enabled: bool) -> Result<()> {
        let marker = data.join(MARKER);
        // Reuse the original state across restarts after an unclean shutdown.
        if self.marker.is_none() && marker.try_exists()? {
            ensure!(
                fs::read(&marker)? == ENABLED,
                "无法识别 Windows 剪贴板历史恢复记录"
            );
            self.marker = Some(marker.clone());
        }
        if !enabled {
            return self.restore();
        }
        // An absent preference and an explicit zero both mean already off.
        // Leave both untouched so only changes we made can be undone.
        if self.read()? == Some(1) {
            if self.marker.is_none() {
                config::atomic(&marker, ENABLED).context("无法备份 Windows 剪贴板历史设置")?;
                self.marker = Some(marker);
            }
            if let Err(e) = self.write(0) {
                self.restore()?;
                return Err(e);
            }
        }
        Ok(())
    }

    pub(super) fn restore(&mut self) -> Result<()> {
        if let Some(marker) = &self.marker {
            if self.read()? == Some(0) {
                self.write(1).context("无法恢复 Windows 剪贴板历史")?;
            }
            if marker.try_exists()? {
                fs::remove_file(marker)?;
            }
            self.marker = None;
        }
        Ok(())
    }
}

impl Drop for WindowsHistory {
    fn drop(&mut self) {
        // A failed restore leaves the marker for the next launch.
        let _ = self.restore();
    }
}

#[cfg(test)]
#[test]
fn pause_restores_only_our_change_and_recovers_after_restart() -> Result<()> {
    let data = config::data_dir()?.join("windows-history");
    fs::create_dir_all(&data)?;
    let marker = data.join(MARKER);
    let mut prefs = WindowsHistory::default();
    assert!(prefs
        .path
        .to_string()
        .starts_with(r"Software\StarDesk-HistoryTest-"));
    prefs.configure(&data, true)?;
    assert_eq!(prefs.read()?, None);
    prefs.write(0)?;
    prefs.configure(&data, true)?;
    prefs.configure(&data, false)?;
    assert!(!marker.try_exists()?);
    assert_eq!(prefs.read()?, Some(0));
    prefs.write(1)?;
    prefs.configure(&data, true)?;
    prefs.configure(&data, true)?;
    assert_eq!(prefs.read()?, Some(0));
    assert!(marker.try_exists()?);
    prefs.configure(&data, false)?;
    assert_eq!(prefs.read()?, Some(1));
    assert!(!marker.try_exists()?);
    {
        let mut session = WindowsHistory::default();
        session.configure(&data, true)?;
        assert_eq!(prefs.read()?, Some(0));
    }
    assert_eq!(prefs.read()?, Some(1));
    prefs.configure(&data, true)?;
    prefs.marker = None; // Simulate a stopped process that did not run Drop.
    let mut restarted = WindowsHistory::default();
    restarted.configure(&data, true)?;
    assert_eq!(restarted.read()?, Some(0));
    restarted.configure(&data, false)?;
    assert_eq!(restarted.read()?, Some(1));
    assert!(!marker.try_exists()?);
    unsafe {
        RegDeleteKeyW(HKEY_CURRENT_USER, &prefs.path).ok()?;
    }
    Ok(())
}
