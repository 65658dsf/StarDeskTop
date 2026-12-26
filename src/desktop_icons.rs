//! Change only the desktop's icon flag. Never hide the Explorer parent of our
//! windows, change files, or replace the user's other folder-view flags.
use anyhow::{ensure, Context, Result};
use std::{
    fs,
    path::{Path, PathBuf},
};
use windows::{
    core::{Interface, BSTR},
    Win32::{
        System::{Com::*, Variant::VARIANT},
        UI::Shell::*,
    },
};

fn desktop_view() -> Result<IShellView> {
    unsafe {
        let windows: IShellWindows = CoCreateInstance(&ShellWindows, None, CLSCTX_LOCAL_SERVER)?;
        let empty = VARIANT::default();
        let mut hwnd = 0;
        let shell =
            windows.FindWindowSW(&empty, &empty, SWC_DESKTOP, &mut hwnd, SWFO_NEEDDISPATCH)?;
        let service: IServiceProvider = shell.cast()?;
        let browser: IShellBrowser = service.QueryService(&SID_STopLevelBrowser)?;
        Ok(browser.QueryActiveShellView()?)
    }
}
fn desktop() -> Result<IFolderView2> {
    Ok(desktop_view()?.cast()?)
}

pub(crate) fn explorer() -> Result<IShellDispatch2> {
    unsafe {
        let dispatch: IDispatch = desktop_view()?.GetItemObject(SVGIO_BACKGROUND)?;
        let view: IShellFolderViewDual = dispatch.cast()?;
        Ok(view.Application()?.cast()?)
    }
}

/// An elevated StarDesk must not implicitly pass its token to apps opened
/// with an ordinary click. Ask the interactive desktop's Explorer to open it.
pub fn open_from_explorer(path: &Path) -> Result<()> {
    execute_from_explorer(path, None)
}

pub fn execute_from_explorer(path: &Path, args: Option<&str>) -> Result<()> {
    let shell = explorer().context("无法连接资源管理器，请稍后重试")?;
    let path = BSTR::from(path.to_str().context("文件路径无效")?);
    let empty = VARIANT::default();
    unsafe {
        shell.ShellExecute(
            &path,
            &args.map(VARIANT::from).unwrap_or_default(),
            &empty,
            &VARIANT::from("open"),
            &VARIANT::from(1),
        )?;
    }
    Ok(())
}
fn hidden(view: &IFolderView2) -> Result<bool> {
    Ok(unsafe { view.GetCurrentFolderFlags()? } & FWF_NOICONS.0 as u32 != 0)
}
fn set_hidden(view: &IFolderView2, value: bool) -> Result<()> {
    let flag = FWF_NOICONS.0 as u32;
    unsafe {
        view.SetCurrentFolderFlags(flag, if value { flag } else { 0 })?;
    }
    ensure!(hidden(view)? == value, "资源管理器未应用桌面图标设置");
    Ok(())
}

pub struct DesktopIcons {
    marker: PathBuf,
    original: Option<bool>,
    last: Option<Option<bool>>,
}
impl DesktopIcons {
    pub fn new(data: &Path) -> Self {
        let marker = data.join("desktop-icons.restore");
        let original = match fs::read(&marker).as_deref() {
            Ok(b"visible") => Some(false),
            Ok(b"hidden") => Some(true),
            _ => None,
        };
        Self {
            marker,
            original,
            last: None,
        }
    }
    pub fn invalidate(&mut self) {
        self.last = None;
    }
    pub fn sync(&mut self, request: Option<bool>) -> Result<()> {
        if self.last == Some(request) {
            return Ok(());
        }
        if request.is_none() && self.original.is_none() {
            self.last = Some(None);
            return Ok(());
        }
        let view = desktop().context("无法连接 Windows 桌面")?;
        let current = hidden(&view)?;
        let original = self.original.unwrap_or(current);
        let desired = request.unwrap_or(original);
        if current != desired {
            if self.original.is_none() {
                // Recover the baseline on the next run after an interrupted exit.
                fs::write(&self.marker, if original { "hidden" } else { "visible" })?;
                self.original = Some(original);
            }
            set_hidden(&view, desired).context("更改 Windows 桌面图标可见性失败")?;
        }
        if desired == original && self.original.is_some() {
            self.original = None;
            let _ = fs::remove_file(&self.marker);
        }
        self.last = Some(request);
        Ok(())
    }
}
impl Drop for DesktopIcons {
    fn drop(&mut self) {
        if self.original.is_some() {
            self.invalidate();
            let _ = self.sync(None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::IconMode;
    #[test]
    fn visibility_follows_only_visible_groups_unless_overridden() {
        assert_eq!(IconMode::Auto.requested(true), Some(true));
        assert_eq!(IconMode::Auto.requested(false), None);
        assert_eq!(IconMode::Show.requested(true), Some(false));
        assert_eq!(IconMode::Hide.requested(false), Some(true));
    }
    #[test]
    #[ignore = "temporarily changes the real Explorer desktop, restores it on drop"]
    fn visibility_roundtrip() -> Result<()> {
        let _runtime = crate::Runtime::new()?;
        let dir = crate::config::data_dir()?;
        fs::create_dir_all(&dir)?;
        let initial = hidden(&desktop()?)?;
        println!("initial hidden={initial}");
        {
            let mut guard = DesktopIcons::new(&dir);
            guard.sync(Some(!initial))?;
            std::thread::sleep(std::time::Duration::from_millis(400));
            ensure!(hidden(&desktop()?)? != initial);
            println!("temporary hidden={}", hidden(&desktop()?)?);
            guard.sync(None)?;
            ensure!(hidden(&desktop()?)? == initial);
            guard.sync(Some(!initial))?;
        }
        ensure!(hidden(&desktop()?)? == initial);
        ensure!(!dir.join("desktop-icons.restore").exists());
        println!("restored hidden={initial}");
        Ok(())
    }
}
