use crate::config::{self, Config, WIDGETS};
use anyhow::{bail, ensure, Context, Result};
use serde_json::{json, Value};
use std::{cell::RefCell, collections::VecDeque, path::PathBuf};

use windows::{
    core::{w, HSTRING, PCWSTR},
    Win32::{
        Foundation::*,
        Graphics::{Dwm::*, Gdi::*},
        System::{Com::*, LibraryLoader::GetModuleHandleW},
        UI::{
            Controls::{MARGINS, WM_MOUSELEAVE},
            HiDpi::*,
            Shell::{Common::COMDLG_FILTERSPEC, *},
            WindowsAndMessaging::*,
        },
    },
};

const CLASS: PCWSTR = w!("NingMeng123.StarDesk");
const APP: PCWSTR = w!("StarDesk");
pub const WAKE: u32 = WM_APP + 7;
pub const UTILITY_KEY: u32 = WM_APP + 9;
pub fn location_settings() -> Result<()> {
    let result = unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            w!("ms-settings:privacy-location"),
            None,
            None,
            SW_SHOWNORMAL,
        )
    };
    ensure!(result.0 as isize > 32, "无法打开 Windows 位置设置");
    Ok(())
}
const TRAY: u32 = WM_APP + 8;
static TASKBAR_CREATED: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
thread_local! {static EVENTS:RefCell<VecDeque<(HWND,Value)>>=const{ RefCell::new(VecDeque::new()) };}

pub fn event(hwnd: HWND, msg: Value) {
    let wake = EVENTS.with(|q| {
        let mut q = q.borrow_mut();
        if msg["cmd"] == "pointer" {
            if let Some((last_hwnd, previous)) = q.back_mut() {
                if *last_hwnd == hwnd && previous["cmd"] == "pointer" {
                    *previous = msg;
                    return false;
                }
            }
        }
        q.push_back((hwnd, msg));
        true
    });
    if !wake {
        return;
    }
    unsafe {
        let _ = PostMessageW(Some(hwnd), WAKE, WPARAM(0), LPARAM(0));
    }
}
pub fn next() -> Option<(HWND, Value)> {
    EVENTS.with(|q| q.borrow_mut().pop_front())
}
pub fn scale() -> f64 {
    unsafe { GetDpiForSystem() as f64 / 96. }
}
fn px(i: i32) -> i32 {
    (i as f64 * scale()).round() as i32
}

unsafe extern "system" fn procedure(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let main = GetWindowLongW(h, GWL_STYLE) as u32 & WS_CHILD.0 == 0;
    let popup = main && (GetWindowLongW(h, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW.0 != 0);
    let scale = GetDpiForWindow(h).max(96) as f32 / 96.;
    let x = l.0 as i16 as f32 / scale;
    let y = (l.0 >> 16) as i16 as f32 / scale;
    match msg {
        WM_SETCURSOR if popup => {
            let cursor = HCURSOR(GetWindowLongPtrW(h, GWLP_USERDATA) as _);
            if !cursor.is_invalid() {
                SetCursor(Some(cursor));
                return LRESULT(1);
            }
        }
        WM_SETCURSOR if !main && GetWindowLongPtrW(h, GWLP_USERDATA) == 1 => {
            let mut point = POINT::default();
            let mut r = RECT::default();
            if GetCursorPos(&mut point).is_ok() && GetWindowRect(h, &mut r).is_ok() {
                let edge = Edges::at(r, point);
                if let Some(cursor) = edge.cursor() {
                    SetCursor(LoadCursorW(None, cursor).ok());
                    return LRESULT(1);
                }
            }
        }
        WM_CANCELMODE => event(h, json!({"cmd":"cancelDrag"})),
        WM_CAPTURECHANGED if !main || l.0 != 0 => event(h, json!({"cmd":"cancelDrag"})),
        // The owner cannot present another GPU frame during IFileDialog::Show.
        // Change activation normally, but keep DefWindowProc from drawing a
        // standard sizing frame over the custom client area while disabled.
        WM_NCACTIVATE if main && !popup && !IsIconic(h).as_bool() => {
            return DefWindowProcW(h, msg, w, LPARAM(-1));
        }
        WM_NCHITTEST if popup => return LRESULT(HTCLIENT as isize),
        WM_ACTIVATE if popup && w.0 as u16 == WA_INACTIVE as u16 && !cfg!(test) => {
            event(h, json!({"cmd":"dismissEditor"}));
        }
        WM_NCHITTEST if main => {
            let mut r = RECT::default();
            let _ = GetWindowRect(h, &mut r);
            let (px, py) = (l.0 as i16 as i32, (l.0 >> 16) as i16 as i32);
            let m = (6. * scale) as i32;
            let hit = if IsZoomed(h).as_bool() {
                HTCLIENT
            } else {
                match (
                    px < r.left + m,
                    px >= r.right - m,
                    py < r.top + m,
                    py >= r.bottom - m,
                ) {
                    (true, _, true, _) => HTTOPLEFT,
                    (_, true, true, _) => HTTOPRIGHT,
                    (true, _, _, true) => HTBOTTOMLEFT,
                    (_, true, _, true) => HTBOTTOMRIGHT,
                    (true, _, _, _) => HTLEFT,
                    (_, true, _, _) => HTRIGHT,
                    (_, _, true, _) => HTTOP,
                    (_, _, _, true) => HTBOTTOM,
                    _ => HTCLIENT,
                }
            };
            return LRESULT(hit as isize);
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let _ = BeginPaint(h, &mut ps);
            let _ = EndPaint(h, &ps);
            event(h, json!({"cmd":"paint"}));
            return LRESULT(0);
        }
        // Don't let DefWindowProc forward icon clicks to Explorer's desktop menu.
        WM_RBUTTONUP | WM_CONTEXTMENU
            if !popup && (msg != WM_CONTEXTMENU || w.0 == h.0 as usize) =>
        {
            let mut client = POINT {
                x: l.0 as i16 as i32,
                y: (l.0 >> 16) as i16 as i32,
            };
            let mut screen = client;
            let valid = if msg == WM_RBUTTONUP {
                ClientToScreen(h, &mut screen).as_bool()
            } else {
                l.0 != -1 && ScreenToClient(h, &mut client).as_bool()
            };
            if valid {
                event(
                    h,
                    json!({"cmd":"context","x":client.x as f32/scale,"y":client.y as f32/scale,
                    "sx":screen.x,"sy":screen.y}),
                );
            }
            return LRESULT(0);
        }
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_MOUSEMOVE | WM_LBUTTONUP => {
            use windows::Win32::UI::Input::KeyboardAndMouse::*;
            let cmd = match msg {
                WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
                    let _ = SetFocus(Some(h));
                    let _ = SetCapture(h);
                    if msg == WM_LBUTTONDBLCLK {
                        "double"
                    } else {
                        "down"
                    }
                }
                WM_LBUTTONUP => "up",
                _ => {
                    let _ = TrackMouseEvent(&mut TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: h,
                        ..Default::default()
                    });
                    "pointer"
                }
            };
            if main {
                event(h, json!({"cmd":cmd,"x":x,"y":y}));
            } else {
                let mut pt = POINT {
                    x: l.0 as i16 as i32,
                    y: (l.0 >> 16) as i16 as i32,
                };
                let _ = ClientToScreen(h, &mut pt);
                let free = GetKeyState(VK_MENU.0 as i32) < 0;
                event(
                    h,
                    json!({"cmd":cmd,"x":x,"y":y,"sx":pt.x,"sy":pt.y,"free":free}),
                );
            }
            // Queue the drop before ReleaseCapture synchronously sends WM_CAPTURECHANGED.
            if msg == WM_LBUTTONUP && GetCapture() == h {
                let _ = ReleaseCapture();
            }
            return LRESULT(0);
        }
        WM_MOUSELEAVE => event(h, json!({"cmd":"leave"})),
        WM_MOUSEWHEEL => {
            event(h, json!({"cmd":"wheel","amount":(w.0>>16)as i16}));
            return LRESULT(0);
        }
        WM_COMMAND if (w.0 >> 16) as u32 == EN_CHANGE => {
            event(h, json!({"cmd":"edited"}));
        }
        WM_COMMAND if (w.0 >> 16) as u32 == EN_KILLFOCUS => {
            event(h, json!({"cmd":"blurEdit","handle":l.0 as u64}));
        }
        WM_CTLCOLOREDIT => {
            let dc = HDC(w.0 as _);
            let _ = SetTextColor(dc, COLORREF(0xffffff));
            let _ = SetBkColor(dc, COLORREF(0x483431));
            let _ = SetDCBrushColor(dc, COLORREF(0x483431));
            return LRESULT(GetStockObject(DC_BRUSH).0 as isize);
        }
        // The creation-time message supplies a RECT directly. Later frame
        // changes supply NCCALCSIZE_PARAMS, whose first field is the same RECT.
        WM_NCCALCSIZE => {
            if IsZoomed(h).as_bool() {
                let rect = &mut *(l.0 as *mut RECT);
                let mut monitor = MONITORINFO {
                    cbSize: size_of::<MONITORINFO>() as u32,
                    ..Default::default()
                };
                let screen = MonitorFromRect(rect, MONITOR_DEFAULTTONEAREST);
                if GetMonitorInfoW(screen, &mut monitor).as_bool() {
                    let area = monitor.rcWork;
                    rect.left = rect.left.max(area.left);
                    rect.right = rect.right.min(area.right);
                    rect.top = rect.top.max(area.top);
                    rect.bottom = rect.bottom.min(area.bottom);
                }
            }
            return LRESULT(0);
        }
        WM_GETMINMAXINFO if !popup => {
            let m = &mut *(l.0 as *mut MINMAXINFO);
            m.ptMinTrackSize = POINT {
                x: px(880).min(GetSystemMetrics(SM_CXSCREEN)),
                y: px(610).min(GetSystemMetrics(SM_CYSCREEN)),
            };
            return LRESULT(0);
        }
        WM_DPICHANGED => {
            let r = *(l.0 as *const RECT);
            let _ = SetWindowPos(
                h,
                None,
                r.left,
                r.top,
                r.right - r.left,
                r.bottom - r.top,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
            return LRESULT(0);
        }
        WM_DISPLAYCHANGE | WM_DWMCOMPOSITIONCHANGED if main => event(h, json!({"cmd":"display"})),
        WM_EXITSIZEMOVE if main => event(h, json!({"cmd":"refreshRate"})),
        WM_ACTIVATE if main && w.0 as u16 != WA_INACTIVE as u16 => {
            event(h, json!({"cmd":"active"}))
        }
        WM_KILLFOCUS if main => event(h, json!({"cmd":"blurKeys"})),
        WM_SETTINGCHANGE if w.0 == SPI_SETDESKWALLPAPER.0 as usize => {
            event(h, json!({"cmd":"background"}))
        }
        id if id != 0 && TASKBAR_CREATED.get() == Some(&id) => event(h, json!({"cmd":"taskbar"})),
        WM_SIZE | WM_SHOWWINDOW => event(h, json!({"cmd":"resize"})),
        WM_CLOSE => {
            event(h, json!({"cmd":"close"}));
            return LRESULT(0);
        }
        WM_ERASEBKGND => return LRESULT(1),
        WM_TIMER if w.0 == 1 => event(h, json!({"cmd":"tick"})),
        TRAY if l.0 == WM_LBUTTONUP as isize => show(h),
        TRAY if l.0 == WM_RBUTTONUP as isize => event(h, json!({"cmd":"trayMenu"})),
        WM_HOTKEY if main => event(h, json!({"cmd":"hotkey","id":w.0 as i32})),
        WM_CLIPBOARDUPDATE if main => event(h, json!({"cmd":"clipboardUpdate"})),
        UTILITY_KEY if main => event(h, json!({"cmd":"utilityKey","id":w.0})),
        _ => {}
    }
    DefWindowProcW(h, msg, w, l)
}
pub fn show(h: HWND) {
    unsafe {
        let _ = ShowWindow(
            h,
            if IsIconic(h).as_bool() {
                SW_RESTORE
            } else if cfg!(test) {
                SW_SHOWNOACTIVATE
            } else {
                SW_SHOW
            },
        );
        let _ = InvalidateRect(Some(h), None, false);
        if !cfg!(test) {
            let _ = SetForegroundWindow(h);
        }
    }
}
pub fn existing(reveal: bool) -> bool {
    if let Ok(h) = unsafe { FindWindowW(CLASS, APP) } {
        if reveal {
            show(h);
        }
        true
    } else {
        false
    }
}

/// A zero-delay logon trigger can beat Explorer. Attach as soon as both
/// desktop and tray exist, without imposing a fixed delay on normal starts.
pub fn wait_for_shell() {
    use std::time::{Duration, Instant};
    let deadline = Instant::now() + Duration::from_secs(30);
    while Instant::now() < deadline {
        if unsafe { FindWindowW(w!("Shell_TrayWnd"), None).is_ok() && desktop_host(true).is_ok() }
            || existing(false)
        {
            return;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}
fn module() -> HINSTANCE {
    unsafe { HINSTANCE(GetModuleHandleW(None).unwrap_or_default().0) }
}
fn icon() -> HICON {
    unsafe {
        LoadIconW(Some(module()), PCWSTR(std::ptr::without_provenance(1)))
            .or_else(|_| LoadIconW(None, IDI_APPLICATION))
            .unwrap_or_default()
    }
}
pub fn workarea() -> RECT {
    unsafe {
        let mut r = RECT::default();
        if SystemParametersInfoW(
            SPI_GETWORKAREA,
            0,
            Some((&mut r as *mut RECT).cast()),
            Default::default(),
        )
        .is_err()
        {
            r.right = GetSystemMetrics(SM_CXSCREEN);
            r.bottom = GetSystemMetrics(SM_CYSCREEN);
        }
        r
    }
}

pub fn register() -> Result<()> {
    unsafe {
        let _ = TASKBAR_CREATED.set(RegisterWindowMessageW(w!("TaskbarCreated")));
        let class = WNDCLASSW {
            hInstance: module(),
            style: CS_DBLCLKS,
            lpszClassName: CLASS,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            hIcon: icon(),
            lpfnWndProc: Some(procedure),
            ..Default::default()
        };
        ensure!(RegisterClassW(&class) != 0, "窗口注册失败");
        Ok(())
    }
}
#[cfg(test)]
pub fn unregister_test_class() -> Result<()> {
    // UnregisterClass also fails if any test window still uses this class.
    unsafe { UnregisterClassW(CLASS, Some(module()))? };
    EVENTS.with(|q| q.borrow_mut().clear());
    Ok(())
}
/// Query the manager's monitor only when it moves or the display mode changes.
pub fn motion_interval(hwnd: HWND) -> std::time::Duration {
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    let mut mode = DEVMODEW {
        dmSize: size_of::<DEVMODEW>() as u16,
        ..Default::default()
    };
    let rate = unsafe {
        let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        if GetMonitorInfoW(monitor, &mut info.monitorInfo).as_bool()
            && EnumDisplaySettingsW(
                PCWSTR(info.szDevice.as_ptr()),
                ENUM_CURRENT_SETTINGS,
                &mut mode,
            )
            .as_bool()
        {
            mode.dmDisplayFrequency.clamp(60, 240)
        } else {
            60
        }
    };
    std::time::Duration::from_secs_f64(1. / f64::from(rate))
}

pub fn main_window() -> Result<HWND> {
    register()?;
    unsafe {
        let work = workarea();
        let sw = work.right - work.left;
        let sh = work.bottom - work.top;
        let width = px(1240).min(sw - 32);
        let height = px(802).min(sh - 32);
        let h = CreateWindowExW(
            WS_EX_APPWINDOW,
            CLASS,
            APP,
            // Keep native resizing, taskbar actions and window snapping, but
            // leave the title and the only set of buttons to the glass header.
            WS_POPUP
                | WS_THICKFRAME
                | WS_SYSMENU
                | WS_MINIMIZEBOX
                | WS_MAXIMIZEBOX
                | WS_CLIPCHILDREN,
            work.left + (sw - width) / 2,
            work.top + (sh - height) / 2,
            width,
            height,
            None,
            None,
            Some(module()),
            None,
        )?;
        let on = 1i32;
        let _ = DwmSetWindowAttribute(
            h,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&on as *const i32).cast(),
            4,
        );
        let corner = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(
            h,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            (&corner as *const DWM_WINDOW_CORNER_PREFERENCE).cast(),
            4,
        );
        let margins = MARGINS {
            cxLeftWidth: -1,
            cxRightWidth: -1,
            cyTopHeight: -1,
            cyBottomHeight: -1,
        };
        let _ = DwmExtendFrameIntoClientArea(h, &margins);
        SetWindowPos(
            h,
            None,
            0,
            0,
            0,
            0,
            SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOZORDER,
        )?;
        SetTimer(Some(h), 1, 2000, None);
        Ok(h)
    }
}

pub fn acrylic(h: HWND, enabled: bool) -> bool {
    let value = if enabled {
        DWMSBT_TRANSIENTWINDOW
    } else {
        DWMSBT_NONE
    };
    unsafe {
        DwmSetWindowAttribute(
            h,
            DWMWA_SYSTEMBACKDROP_TYPE,
            (&value as *const DWM_SYSTEMBACKDROP_TYPE).cast(),
            4,
        )
        .is_ok()
            && enabled
    }
}

pub fn notify(h: HWND, message: &str) {
    let mut title = [0u16; 64];
    let mut info = [0u16; 256];
    for (slot, c) in title.iter_mut().take(63).zip("StarDesk".encode_utf16()) {
        *slot = c;
    }
    for (slot, c) in info.iter_mut().take(255).zip(message.encode_utf16()) {
        *slot = c;
    }
    let data = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: h,
        uID: 1,
        uFlags: NIF_INFO,
        szInfoTitle: title,
        szInfo: info,
        dwInfoFlags: NIIF_INFO,
        ..Default::default()
    };
    unsafe {
        let _ = Shell_NotifyIconW(NIM_MODIFY, &data);
    }
}

pub fn tray(h: HWND, enable: bool) -> bool {
    let mut data = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: h,
        uID: 1,
        uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
        uCallbackMessage: TRAY,
        hIcon: icon(),
        ..Default::default()
    };
    let name: Vec<_> = "StarDesk".encode_utf16().collect();
    // NOTIFYICONDATAW is packed on x86. Borrow an aligned local array.
    let mut tip = data.szTip;
    tip[..name.len()].copy_from_slice(&name);
    data.szTip = tip;
    unsafe {
        // TaskbarCreated may arrive just after a successful initial NIM_ADD.
        if enable {
            Shell_NotifyIconW(NIM_ADD, &data).as_bool()
                || Shell_NotifyIconW(NIM_MODIFY, &data).as_bool()
        } else {
            Shell_NotifyIconW(NIM_DELETE, &data).as_bool()
        }
    }
}
pub fn tray_menu(h: HWND, cfg: &Config, paused: bool, hidden: bool) -> Result<u32> {
    unsafe {
        let m = CreatePopupMenu()?;
        let selected = (|| -> Result<u32> {
            AppendMenuW(m, MF_STRING, 1, w!("打开 StarDesk"))?;
            AppendMenuW(
                m,
                MF_STRING,
                2,
                if hidden {
                    w!("显示桌面组件")
                } else {
                    w!("隐藏桌面组件")
                },
            )?;
            AppendMenuW(m, MF_SEPARATOR, 0, None)?;
            AppendMenuW(m, MF_STRING, 10, w!("截图与录屏…"))?;
            AppendMenuW(m, MF_STRING, 11, w!("剪贴板历史…"))?;
            AppendMenuW(m, MF_STRING, 12, w!("剪贴板与截图设置…"))?;
            AppendMenuW(m, MF_SEPARATOR, 0, None)?;
            AppendMenuW(m, MF_STRING, 4, w!("上一张壁纸"))?;
            AppendMenuW(m, MF_STRING, 5, w!("下一张壁纸"))?;
            AppendMenuW(m, MF_STRING, 6, w!("随机切换"))?;
            AppendMenuW(
                m,
                MF_STRING,
                7,
                if paused {
                    w!("继续播放")
                } else {
                    w!("暂停壁纸")
                },
            )?;
            AppendMenuW(m, MF_SEPARATOR, 0, None)?;
            let profiles = CreatePopupMenu()?;
            AppendMenuW(m, MF_POPUP, profiles.0 as usize, w!("桌面方案"))?;
            for (i, profile) in cfg.studio.profiles.iter().enumerate() {
                let flags = if cfg.studio.active.as_ref() == Some(&profile.name) {
                    MF_CHECKED
                } else {
                    MF_STRING
                };
                AppendMenuW(
                    profiles,
                    flags,
                    100 + i,
                    &HSTRING::from(profile.name.replace('&', "&&")),
                )?;
            }
            if !cfg.studio.profiles.is_empty() {
                AppendMenuW(profiles, MF_SEPARATOR, 0, None)?;
            }
            AppendMenuW(profiles, MF_STRING, 8, w!("管理方案…"))?;
            AppendMenuW(m, MF_STRING, 9, w!("编辑桌面布局"))?;
            AppendMenuW(m, MF_SEPARATOR, 0, None)?;
            AppendMenuW(m, MF_STRING, 3, w!("退出 StarDesk"))?;
            let mut p = POINT::default();
            GetCursorPos(&mut p)?;
            let _ = SetForegroundWindow(h);
            Ok(
                TrackPopupMenu(m, TPM_RETURNCMD | TPM_RIGHTBUTTON, p.x, p.y, None, h, None).0
                    as u32,
            )
        })();
        DestroyMenu(m)?;
        selected
    }
}

/// The shell owns the overwrite prompt. Exporting never touches program files.
pub fn backup_dialog(h: HWND, save: bool) -> Result<Option<PathBuf>> {
    unsafe {
        let dialog: IFileDialog = if save {
            CoCreateInstance(&FileSaveDialog, None, CLSCTX_INPROC_SERVER)?
        } else {
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?
        };
        dialog.SetOptions(
            FOS_FORCEFILESYSTEM
                | FOS_NOCHANGEDIR
                | FOS_DONTADDTORECENT
                | FOS_PATHMUSTEXIST
                | if save {
                    FOS_OVERWRITEPROMPT
                } else {
                    FOS_FILEMUSTEXIST
                },
        )?;
        dialog.SetFileTypes(&[COMDLG_FILTERSPEC {
            pszName: w!("StarDesk 配置备份"),
            pszSpec: w!("*.json"),
        }])?;
        dialog.SetDefaultExtension(w!("json"))?;
        if save {
            dialog.SetTitle(w!("导出桌面配置"))?;
            dialog.SetFileName(w!("StarDesk-backup.json"))?;
        } else {
            dialog.SetTitle(w!("选择要恢复的 StarDesk 配置"))?;
        }
        if let Err(e) = dialog.Show(Some(h)) {
            if e.code() == ERROR_CANCELLED.to_hresult() {
                return Ok(None);
            }
            return Err(e.into());
        }
        Ok(Some(
            owned_path(dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?).into(),
        ))
    }
}

pub unsafe fn owned_path(path: windows::core::PWSTR) -> String {
    let name = path.to_string().unwrap_or_default();
    CoTaskMemFree(Some(path.0.cast()));
    name
}

pub fn pick(h: HWND, apps: bool, directory: bool) -> Result<Vec<PathBuf>> {
    unsafe {
        let dlg: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
        let mut opts = FOS_FORCEFILESYSTEM
            | FOS_ALLOWMULTISELECT
            | FOS_NOCHANGEDIR
            | FOS_DONTADDTORECENT
            | FOS_FILEMUSTEXIST;
        if directory {
            opts |= FOS_PICKFOLDERS
        }
        if apps {
            opts |= FOS_NODEREFERENCELINKS
        }
        dlg.SetOptions(opts)?;
        dlg.SetTitle(if apps {
            w!("添加到图标分组")
        } else {
            w!("导入壁纸或 Wallpaper Engine 项目")
        })?;
        if !directory {
            let filters = if apps {
                vec![
                    COMDLG_FILTERSPEC { pszName: w!("所有文件"), pszSpec: w!("*.*") },
                    COMDLG_FILTERSPEC { pszName: w!("应用与快捷方式"), pszSpec: w!("*.exe;*.lnk;*.url;*.appref-ms") },
                    COMDLG_FILTERSPEC { pszName: w!("文档、演示文稿与表格"), pszSpec: w!("*.doc;*.docx;*.txt;*.md;*.pdf;*.ppt;*.pptx;*.xls;*.xlsx;*.csv") },
                    COMDLG_FILTERSPEC { pszName: w!("图片、视频与音频"), pszSpec: w!("*.jpg;*.jpeg;*.png;*.webp;*.gif;*.mp4;*.mpkg;*.mkv;*.mov;*.webm;*.mp3;*.wav;*.flac") },
                ]
            } else {
                vec![
                    COMDLG_FILTERSPEC{pszName:w!("所有壁纸"),pszSpec:w!("*.mp4;*.mpkg;*.webm;*.mov;*.m4v;*.ogv;*.html;*.htm;*.json;*.pkg;*.png;*.jpg;*.jpeg;*.gif;*.webp;*.bmp;*.avif")},
                    COMDLG_FILTERSPEC{pszName:w!("MPKG 视频壁纸"),pszSpec:w!("*.mpkg")},
                    COMDLG_FILTERSPEC{pszName:w!("Wallpaper Engine 项目"),pszSpec:w!("project.json;*.pkg;*.mpkg")}]
            };
            dlg.SetFileTypes(&filters)?;
        }
        if let Err(e) = dlg.Show(Some(h)) {
            if e.code() == ERROR_CANCELLED.to_hresult() {
                return Ok(vec![]);
            }
            return Err(e.into());
        }
        let result = dlg.GetResults()?;
        let mut paths = vec![];
        for i in 0..result.GetCount()? {
            let path = result.GetItemAt(i)?.GetDisplayName(SIGDN_FILESYSPATH)?;
            paths.push(PathBuf::from(owned_path(path)));
        }
        Ok(paths)
    }
}

#[cfg(test)]
thread_local! {
    pub(crate) static TEST_PARENT: std::cell::Cell<Option<HWND>> = const { std::cell::Cell::new(None) };
}

// Explorer on current Windows 11 puts a layered DefView above a child WorkerW.
// Older versions expose the wallpaper WorkerW as a separate top-level window.
unsafe fn desktop_host(widget: bool) -> Result<(HWND, HWND, bool)> {
    #[cfg(test)]
    if let Some(parent) = TEST_PARENT.get() {
        ensure!(IsWindow(Some(parent)).as_bool() && !IsWindowVisible(parent).as_bool());
        return Ok((parent, HWND_TOP, true));
    }
    let progman =
        FindWindowW(w!("Progman"), None).map_err(|_| anyhow::anyhow!("未找到 Windows 桌面"))?;
    if !widget {
        let _ = SendMessageTimeoutW(
            progman,
            0x052c,
            WPARAM(0xd),
            LPARAM(1),
            SMTO_ABORTIFHUNG,
            1000,
            None,
        );
    }
    let mut host = progman;
    let mut prev = None;
    loop {
        if let Ok(view) = FindWindowExW(Some(host), None, w!("SHELLDLL_DefView"), None) {
            let raised = host == progman
                && (GetWindowLongPtrW(progman, GWL_EXSTYLE) as u32 & WS_EX_NOREDIRECTIONBITMAP.0
                    != 0
                    || FindWindowExW(Some(host), None, w!("WorkerW"), None).is_ok());
            if widget {
                return Ok((host, HWND_TOP, true));
            }
            if raised {
                return Ok((progman, view, true));
            }
            if let Ok(worker) = FindWindowExW(None, Some(host), w!("WorkerW"), None) {
                return Ok((worker, HWND_TOP, false));
            }
            break;
        }
        let Ok(worker) = FindWindowExW(None, prev, w!("WorkerW"), None) else {
            break;
        };
        prev = Some(worker);
        host = worker;
    }
    bail!("无法连接桌面图层，请确认资源管理器正在运行")
}

pub fn clamp(x: i32, y: i32, width: i32, height: i32) -> (i32, i32) {
    let r = workarea();
    (
        x.clamp(r.left, r.left.max(r.right - width)),
        y.clamp(r.top, r.top.max(r.bottom - height)),
    )
}
pub fn place(h: HWND, x: i32, y: i32) -> Result<(i32, i32)> {
    unsafe {
        let mut r = RECT::default();
        GetWindowRect(h, &mut r)?;
        let (x, y) = clamp(x, y, r.right - r.left, r.bottom - r.top);
        let mut p = POINT { x, y };
        let _ = ScreenToClient(GetParent(h)?, &mut p);
        SetWindowPos(
            h,
            Some(HWND_TOP),
            p.x,
            p.y,
            0,
            0,
            SWP_NOSIZE | SWP_NOACTIVATE,
        )?;
        Ok((x, y))
    }
}
// Candidate edges are derived from the other StarDesk windows. Prefer an
// empty slot; when the screen fills up use the least overlapping position.
fn vacant_slot(area: RECT, preferred: RECT, occupied: &[RECT], gap: i32) -> RECT {
    let w = preferred.right - preferred.left;
    let h = preferred.bottom - preferred.top;
    let max_x = (area.right - w).max(area.left);
    let max_y = (area.bottom - h).max(area.top);
    let mut xs = vec![preferred.left, max_x - gap, area.left + gap];
    let mut ys = vec![preferred.top, area.top + gap, max_y - gap];
    for r in occupied {
        xs.extend([r.left - w - gap, r.right + gap, r.left, r.right - w]);
        ys.extend([r.top - h - gap, r.bottom + gap, r.top, r.bottom - h]);
    }
    xs.iter_mut()
        .for_each(|x| *x = (*x).clamp(area.left, max_x));
    ys.iter_mut().for_each(|y| *y = (*y).clamp(area.top, max_y));
    xs.sort_unstable();
    xs.dedup();
    ys.sort_unstable();
    ys.dedup();
    let mut best = preferred;
    let mut score = (i64::MAX, i64::MAX);
    for &x in &xs {
        for &y in &ys {
            let overlap: i64 = occupied
                .iter()
                .map(|r| {
                    let dx = (r.right.min(x + w + gap) - r.left.max(x - gap)).max(0);
                    let dy = (r.bottom.min(y + h + gap) - r.top.max(y - gap)).max(0);
                    i64::from(dx) * i64::from(dy)
                })
                .sum();
            let distance = (i64::from(x) - i64::from(preferred.left)).abs() * 2
                + (i64::from(y) - i64::from(preferred.top)).abs();
            if (overlap, distance) < score {
                score = (overlap, distance);
                best = RECT {
                    left: x,
                    top: y,
                    right: x + w,
                    bottom: y + h,
                };
            }
        }
    }
    best
}
pub fn bounds(h: HWND) -> Result<RECT> {
    let mut r = RECT::default();
    unsafe {
        GetWindowRect(h, &mut r)?;
    }
    Ok(r)
}
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct Edges(pub i32, pub i32);
impl Edges {
    pub fn at(r: RECT, p: POINT) -> Self {
        let dx = (p.x - r.left).min(r.right - p.x);
        let dy = (p.y - r.top).min(r.bottom - p.y);
        let edge = if dx < px(18) && dy < px(18) {
            px(18)
        } else {
            px(7)
        };
        let axis = |start: i32, end: i32, at: i32| {
            if at - start < edge {
                -1
            } else if end - at <= edge {
                1
            } else {
                0
            }
        };
        Self(axis(r.left, r.right, p.x), axis(r.top, r.bottom, p.y))
    }
    pub fn cursor(self) -> Option<PCWSTR> {
        Some(match (self.0, self.1) {
            (0, 0) => return None,
            (_, 0) => IDC_SIZEWE,
            (0, _) => IDC_SIZENS,
            (a, b) if a == b => IDC_SIZENWSE,
            _ => IDC_SIZENESW,
        })
    }
    pub fn resize(self, start: RECT, delta: (i32, i32), key: &str) -> RECT {
        let area = workarea();
        let (w, h) = minimum_size(key);
        let (w, h) = (px(w), px(h));
        let mut r = start;
        if self.0 < 0 {
            r.left = (r.left + delta.0).clamp(area.left, (r.right - w).max(area.left));
        }
        if self.0 > 0 {
            r.right = (r.right + delta.0).clamp((r.left + w).min(area.right), area.right);
        }
        if self.1 < 0 {
            r.top = (r.top + delta.1).clamp(area.top, (r.bottom - h).max(area.top));
        }
        if self.1 > 0 {
            r.bottom = (r.bottom + delta.1).clamp((r.top + h).min(area.bottom), area.bottom);
        }
        r
    }
}
fn minimum_size(key: &str) -> (i32, i32) {
    match key {
        "calendar" => (246, 265),
        "clock" => (205, 136),
        "system" | "custom" => (196, 146),
        "note" => (194, 120),
        "todo" => (243, 190),
        "weather" => (246, 179),
        "countdown" | "pomodoro" => (242, 178),
        _ => (256, 149),
    }
}
pub fn resize_widget(hwnd: HWND, rect: RECT, radius: u8) -> Result<(i32, i32)> {
    let (w, h) = (rect.right - rect.left, rect.bottom - rect.top);
    let mut origin = POINT {
        x: rect.left,
        y: rect.top,
    };
    unsafe {
        let _ = ScreenToClient(GetParent(hwnd)?, &mut origin);
        SetWindowPos(
            hwnd,
            Some(HWND_TOP),
            origin.x,
            origin.y,
            w,
            h,
            SWP_NOACTIVATE,
        )?;
        round_widget(hwnd, w, h, radius)?;
    }
    Ok((
        (w as f64 / scale()).round() as i32,
        (h as f64 / scale()).round() as i32,
    ))
}
pub fn set_radius(hwnd: HWND, radius: u8) -> Result<()> {
    let r = bounds(hwnd)?;
    unsafe { round_widget(hwnd, r.right - r.left, r.bottom - r.top, radius) }
}
unsafe fn round_widget(hwnd: HWND, width: i32, height: i32, radius: u8) -> Result<()> {
    let diameter = px(i32::from(radius) * 2 + 2).min(width.min(height));
    let region = if radius == 0 {
        CreateRectRgn(0, 0, width, height)
    } else {
        CreateRoundRectRgn(0, 0, width + 1, height + 1, diameter, diameter)
    };
    if SetWindowRgn(hwnd, Some(region), true) == 0 {
        let _ = DeleteObject(region.into());
        bail!("设置组件圆角失败");
    }
    Ok(())
}
pub fn widget_bounds(key: &str, cfg: &Config, count: usize, occupied: &[RECT]) -> Option<RECT> {
    let (w, h, dx, dy) = if config::group_name(key).is_some() {
        (340, config::group_height(count), 0, 0)
    } else {
        let &(_, w, h, dx, dy) = WIDGETS.iter().find(|v| v.0 == key)?;
        (w, h, dx, dy)
    };
    let r = workarea();
    let (mw, mh) = minimum_size(key);
    let (w, h) = cfg
        .sizes
        .get(key)
        .map(|(w, h)| ((*w).max(mw), (*h).max(mh)))
        .unwrap_or((w, h));
    let h = if cfg.collapsed.contains(key) { 48 } else { h };
    let (w, h) = (
        w.min(((r.right - r.left) as f64 / scale()).floor() as i32),
        h.min(((r.bottom - r.top) as f64 / scale()).floor() as i32),
    );
    let (x, y) = cfg
        .positions
        .get(key)
        .copied()
        .unwrap_or((r.right - px(w + dx + 28), r.top + px(dy + 28)));
    let (x, y) = clamp(x, y, px(w), px(h));
    let preferred = RECT {
        left: x,
        top: y,
        right: x + px(w),
        bottom: y + px(h),
    };
    Some(
        if cfg.positions.contains_key(key) && !occupied.iter().any(|v| v.left == x && v.top == y) {
            preferred
        } else {
            vacant_slot(r, preferred, occupied, px(12))
        },
    )
}
pub fn layer(kind: &str, cfg: &Config, bounds: Option<RECT>) -> Result<HWND> {
    let widget = kind != "player";
    unsafe {
        let (parent, after, layered) = desktop_host(widget)?;
        let (x, y, width, height) = if let Some(r) = bounds {
            (r.left, r.top, r.right - r.left, r.bottom - r.top)
        } else {
            ensure!(!widget, "未知的组件类型");
            (
                0,
                0,
                GetSystemMetrics(SM_CXSCREEN),
                GetSystemMetrics(SM_CYSCREEN),
            )
        };
        let mut point = POINT { x, y };
        let _ = ScreenToClient(parent, &mut point);
        let mut ex = WS_EX_TOOLWINDOW;
        if layered {
            ex |= WS_EX_LAYERED;
        }
        if !widget {
            ex |= WS_EX_NOACTIVATE | WS_EX_TRANSPARENT;
        }
        let caption = match kind {
            "system" => "系统状态",
            "custom" => config::CARD_TITLE,
            _ => kind,
        };
        let h = CreateWindowExW(
            ex,
            CLASS,
            &HSTRING::from(format!("StarDesk · {caption}")),
            WS_CHILD | WS_CLIPCHILDREN | WS_CLIPSIBLINGS,
            point.x,
            point.y,
            width,
            height,
            Some(parent),
            None,
            Some(module()),
            None,
        )
        .context("创建桌面子窗口失败")?;
        if layered {
            SetLayeredWindowAttributes(
                h,
                COLORREF(0),
                if widget {
                    cfg.studio.style(kind).alpha(cfg.opacity)
                } else {
                    255
                },
                LWA_ALPHA,
            )
            .context("无法启用桌面分层窗口")?;
        }
        if widget {
            round_widget(h, width, height, cfg.studio.style(kind).radius())?;
        }
        SetWindowPos(
            h,
            Some(after),
            point.x,
            point.y,
            width,
            height,
            SWP_NOACTIVATE,
        )
        .context("无法将窗口放置在桌面图层")?;
        Ok(h)
    }
}

/// An interactive group editor or a click-through icon carried by the pointer.
pub fn utility_popup(title: &str, r: RECT, rounded: bool) -> Result<HWND> {
    unsafe {
        let h = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            CLASS,
            &HSTRING::from(title),
            WS_POPUP | WS_CLIPCHILDREN,
            r.left,
            r.top,
            r.right - r.left,
            r.bottom - r.top,
            None,
            None,
            Some(module()),
            None,
        )?;
        let corners = if rounded {
            DWMWCP_ROUND
        } else {
            DWMWCP_DONOTROUND
        };
        let _ = DwmSetWindowAttribute(
            h,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            (&corners as *const DWM_WINDOW_CORNER_PREFERENCE).cast(),
            4,
        );
        Ok(h)
    }
}

pub fn group_popup(origin: POINT, size: (i32, i32), preview: bool) -> Result<HWND> {
    let (width, height) = (px(size.0), px(size.1));
    let (x, y) = clamp(origin.x, origin.y, width, height);
    let mut ex = WS_EX_TOOLWINDOW;
    if preview {
        ex |= WS_EX_NOACTIVATE | WS_EX_TRANSPARENT | WS_EX_LAYERED;
    }
    unsafe {
        let h = CreateWindowExW(
            ex,
            CLASS,
            if preview { w!("") } else { w!("编辑分组") },
            WS_POPUP | WS_CLIPCHILDREN,
            x,
            y,
            width,
            height,
            None,
            None,
            Some(module()),
            None,
        )?;
        let init = round_widget(h, width, height, 20).and_then(|_| {
            if preview {
                SetLayeredWindowAttributes(h, COLORREF(0), 238, LWA_ALPHA)?;
            }
            Ok(())
        });
        if let Err(e) = init {
            let _ = DestroyWindow(h);
            return Err(e);
        }
        Ok(h)
    }
}

pub fn follow_pointer(h: HWND, pt: POINT) -> Result<()> {
    let r = bounds(h)?;
    let area = workarea();
    let place = |p, n, end| {
        if p + px(14) + n <= end {
            p + px(14)
        } else {
            p - px(14) - n
        }
    };
    let x = place(pt.x, r.right - r.left, area.right);
    let y = place(pt.y, r.bottom - r.top, area.bottom);
    if (r.left, r.top) == (x, y) && unsafe { IsWindowVisible(h).as_bool() } {
        return Ok(());
    }
    let mut flags = SWP_NOSIZE | SWP_NOACTIVATE;
    if !cfg!(test) {
        flags |= SWP_SHOWWINDOW;
    }
    unsafe {
        SetWindowPos(h, Some(HWND_TOPMOST), x, y, 0, 0, flags)?;
    }
    Ok(())
}

// Win32 edit controls keep IME, copy/paste, selection and undo native.
pub struct Editor {
    pub hwnd: HWND,
    pub kind: &'static str,
    font: HFONT,
}
impl Editor {
    pub fn new(owner: HWND, kind: &'static str, r: [f32; 4], text: &str) -> Result<Self> {
        unsafe {
            let scale = GetDpiForWindow(owner).max(96) as f32 / 96.;
            let [x, y, wid, hei] = r.map(|v| (v * scale).round() as i32);
            let flags = if kind == "note" {
                ES_MULTILINE | ES_AUTOVSCROLL | ES_WANTRETURN
            } else {
                ES_AUTOHSCROLL
            };
            let hwnd = CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                w!("EDIT"),
                &HSTRING::from(text.replace("\r\n", "\n").replace('\n', "\r\n")),
                WS_CHILD | WS_VISIBLE | WINDOW_STYLE(flags as u32),
                x,
                y,
                wid,
                hei,
                Some(owner),
                None,
                Some(module()),
                None,
            )?;
            let font = CreateFontW(
                -(14. * scale).round() as i32,
                0,
                0,
                0,
                400,
                0,
                0,
                0,
                DEFAULT_CHARSET,
                OUT_DEFAULT_PRECIS,
                CLIP_DEFAULT_PRECIS,
                CLEARTYPE_QUALITY,
                0,
                w!("Microsoft YaHei UI"),
            );
            SendMessageW(hwnd, WM_SETFONT, Some(WPARAM(font.0 as _)), Some(LPARAM(1)));
            SendMessageW(
                hwnd,
                0x00c5,
                Some(WPARAM(match kind {
                    "note" => 3000,
                    "group" => 16,
                    "rename" => 255,
                    _ => 128,
                })),
                None,
            );
            SendMessageW(hwnd, 0x00b1, Some(WPARAM(0)), Some(LPARAM(-1)));
            if IsWindowVisible(owner).as_bool() && !cfg!(test) {
                let _ = windows::Win32::UI::Input::KeyboardAndMouse::SetFocus(Some(hwnd));
            }
            Ok(Self { hwnd, kind, font })
        }
    }
    pub fn text(&self) -> String {
        let mut s = [0u16; 6100];
        let len = unsafe { GetWindowTextW(self.hwnd, &mut s) };
        String::from_utf16_lossy(&s[..len as usize]).replace("\r\n", "\n")
    }
}
impl Drop for Editor {
    fn drop(&mut self) {
        unsafe {
            if IsWindow(Some(self.hwnd)).as_bool() {
                let _ = DestroyWindow(self.hwnd);
            }
            let _ = DeleteObject(self.font.into());
        }
    }
}
#[cfg(test)]
mod placement_tests {
    use super::*;
    #[test]
    fn new_desktop_cards_fit_around_existing_ones() {
        let area = RECT {
            left: 0,
            top: 0,
            right: 1366,
            bottom: 728,
        };
        let first = RECT {
            left: 998,
            top: 28,
            right: 1338,
            bottom: 328,
        };
        let mut placed = vec![first];
        for _ in 0..5 {
            let r = vacant_slot(area, first, &placed, 12);
            assert!(r.left >= 0 && r.top >= 0 && r.right <= area.right && r.bottom <= area.bottom);
            assert!(placed.iter().all(|v| v.bottom <= r.top
                || v.top >= r.bottom
                || v.right <= r.left
                || v.left >= r.right));
            placed.push(r);
        }
    }
}
