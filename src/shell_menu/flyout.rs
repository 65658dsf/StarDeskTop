//! Small native popup for the compact layout. All item-specific commands
//! are identified by canonical Explorer verbs, never by a translated caption.
use super::*;
use std::{cell::Cell, collections::BTreeMap, path::Path};
use windows::Win32::{
    Graphics::{Dwm::*, Gdi::*},
    System::{Com::*, Registry::*},
    UI::Input::KeyboardAndMouse::*,
};
use windows::{core::BOOL, Win32::UI::HiDpi::GetDpiForWindow};

pub const MORE: i32 = -1;
pub const RENAME: i32 = -2;
const WIDTH: i32 = 330;
const CANCEL: u32 = WM_APP + 53;

struct Button {
    caption: &'static str,
    glyph: u16,
    code: i32,
    bounds: RECT,
    top: bool,
}
struct Panel {
    file_icon: HICON,
    buttons: Vec<Button>,
    rules: Vec<i32>,
    scale: f32,
    size: (i32, i32),
    hot: Cell<Option<usize>>,
    dark: bool,
    tint: [u8; 3],
}
impl Drop for Panel {
    fn drop(&mut self) {
        if !self.file_icon.is_invalid() {
            unsafe {
                let _ = DestroyIcon(self.file_icon);
            }
        }
    }
}

fn personalize() -> (bool, [u8; 3]) {
    unsafe {
        let mut light = 1u32;
        let mut color = 0xffb16300u32;
        for (key, name, val) in [
            (
                w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
                w!("AppsUseLightTheme"),
                &mut light,
            ),
            (
                w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Accent"),
                w!("AccentColorMenu"),
                &mut color,
            ),
        ] {
            let _ = RegGetValueW(
                HKEY_CURRENT_USER,
                key,
                name,
                RRF_RT_REG_DWORD,
                None,
                Some((val as *mut u32).cast()),
                Some(&mut 4),
            );
        }
        let [r, g, b, _] = color.to_le_bytes();
        (light == 0, [r, g, b])
    }
}

impl Panel {
    unsafe fn for_icon(actions: &BTreeMap<String, i32>, scale: f32, icon: &str) -> Self {
        let mut panel = Self::new(actions, scale);
        panel.file_icon = cached_icon(icon, scale).unwrap_or_default();
        panel
    }

    fn new(actions: &BTreeMap<String, i32>, scale: f32) -> Self {
        let px = |v: i32| (v as f32 * scale).round() as i32;
        let rect = |x, y, w, h| RECT {
            left: px(x),
            top: px(y),
            right: px(x + w),
            bottom: px(y + h),
        };
        let mut buttons = Vec::new();
        let mut rules = Vec::new();
        let tools = [
            ("cut", "剪切", 0xe8c6),
            ("copy", "复制", 0xe8c8),
            ("rename", "重命名", 0xe8ac),
            ("windows.modernshare", "共享", 0xe72d),
            ("delete", "删除", 0xe74d),
        ];
        let count = tools.iter().filter(|t| actions.contains_key(t.0)).count() as i32;
        let mut y = 6;
        if count > 0 {
            let w = (WIDTH - 10) / count;
            for (verb, caption, glyph) in tools {
                if let Some(&code) = actions.get(verb) {
                    buttons.push(Button {
                        caption,
                        glyph,
                        code,
                        bounds: rect(5 + w * buttons.len() as i32, 4, w, 51),
                        top: true,
                    });
                }
            }
            rules.push(px(59));
            y = 64;
        }
        for (verb, caption, glyph) in [
            ("open", "打开", 0xe8e5),
            ("opencontaining", "打开文件所在的位置", 0xe8b7),
            ("runas", "以管理员身份运行", 0xea18),
            ("copyaspath", "复制文件地址", 0xe71b),
            ("toggle_start", "固定到“开始”或取消固定", 0xe718),
            ("pintostartscreen", "固定到“开始”", 0xe718),
            ("unpinfromstart", "从“开始”取消固定", 0xe77a),
            ("pintohomefile", "添加到收藏夹", 0xe734),
            ("pintohome", "固定到快速访问", 0xe718),
            ("properties", "属性", 0xe946),
            ("more", "显示更多选项", 0xe712),
        ] {
            let code = if verb == "more" {
                MORE
            } else if let Some(&n) = actions.get(verb) {
                n
            } else {
                continue;
            };
            if verb == "properties" || verb == "more" {
                rules.push(px(y + 4));
                y += 9;
            }
            buttons.push(Button {
                caption,
                glyph,
                code,
                bounds: rect(5, y, WIDTH - 10, 33),
                top: false,
            });
            y += 33;
        }
        let (dark, tint) = personalize();
        Self {
            buttons,
            rules,
            scale,
            size: (px(WIDTH), px(y + 5)),
            hot: Cell::new(None),
            file_icon: HICON::default(),
            dark,
            tint,
        }
    }
    fn hit(&self, l: LPARAM) -> Option<usize> {
        let (x, y) = (l.0 as i16 as i32, (l.0 >> 16) as i16 as i32);
        self.buttons.iter().position(|b| {
            x >= b.bounds.left && x < b.bounds.right && y >= b.bounds.top && y < b.bounds.bottom
        })
    }
    unsafe fn paint(&self, dc: HDC) {
        let px = |v: i32| (v as f32 * self.scale).round() as i32;
        let (width, height) = self.size;
        let fg = COLORREF(if self.dark { 0xfdfbfa } else { 0x221b17 });
        let tint = |base: f32, mix: f32| {
            let [r, g, b] = self
                .tint
                .map(|c| (base * (1. - mix) + c as f32 * mix) as u8);
            COLORREF(u32::from_le_bytes([r, g, b, 0]))
        };
        let bg = if self.dark {
            tint(26., 0.31)
        } else {
            tint(253., 0.08)
        };
        let hovered = if self.dark {
            tint(60., 0.37)
        } else {
            tint(236., 0.15)
        };
        let rule = if self.dark {
            tint(83., 0.36)
        } else {
            tint(207., 0.13)
        };
        let glyph = if self.dark {
            tint(255., 0.24)
        } else {
            tint(18., 0.35)
        };
        let font = |face: PCWSTR, height: i32| {
            CreateFontW(
                -px(height),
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
                face,
            )
        };
        let label = font(w!("Microsoft YaHei UI"), 14);
        let small = font(w!("Microsoft YaHei UI"), 12);
        let symbols = font(
            if compact(crate::config::MenuStyle::Auto) {
                w!("Segoe Fluent Icons")
            } else {
                w!("Segoe MDL2 Assets")
            },
            16,
        );
        let old = SaveDC(dc);
        let brush = GetStockObject(DC_BRUSH);
        SelectObject(dc, brush);
        SelectObject(dc, GetStockObject(NULL_PEN));
        SetBkMode(dc, TRANSPARENT);
        SetDCBrushColor(dc, bg);
        let _ = Rectangle(dc, 0, 0, width + 1, height + 1);
        SetDCBrushColor(dc, rule);
        for &y in &self.rules {
            let _ = Rectangle(dc, 0, y, width + 1, y + 2);
        }
        for (idx, b) in self.buttons.iter().enumerate() {
            let mut r = b.bounds;
            if self.hot.get() == Some(idx) {
                SetDCBrushColor(dc, hovered);
                let _ = RoundRect(dc, r.left, r.top, r.right, r.bottom, px(10), px(10));
            }
            let mut icon = r;
            if b.top {
                icon.bottom = icon.top + px(30);
                r.top += px(26);
            } else {
                icon.right = icon.left + px(38);
                r.left += px(39);
            }
            if b.caption == "打开" && !self.file_icon.is_invalid() {
                let s = px(16);
                let _ = DrawIconEx(
                    dc,
                    (icon.left + icon.right - s) / 2,
                    (icon.top + icon.bottom - s) / 2,
                    self.file_icon,
                    s,
                    s,
                    0,
                    None,
                    DI_NORMAL,
                );
            } else {
                SelectObject(dc, symbols.into());
                SetTextColor(dc, glyph);
                DrawTextW(
                    dc,
                    &mut [b.glyph],
                    &mut icon,
                    DT_SINGLELINE | DT_VCENTER | DT_CENTER,
                );
            }
            SelectObject(dc, if b.top { small } else { label }.into());
            SetTextColor(dc, fg);
            let align = if b.top { DT_CENTER } else { DT_LEFT };
            DrawTextW(
                dc,
                &mut b.caption.encode_utf16().collect::<Vec<_>>(),
                &mut r,
                DT_SINGLELINE | DT_VCENTER | align | DT_NOPREFIX,
            );
            let hotkey = match b.caption {
                "打开" => "Enter",
                "属性" => "Alt+Enter",
                "显示更多选项" => "Shift+F10",
                _ => continue,
            };
            r.right -= px(14);
            SelectObject(dc, small.into());
            SetTextColor(dc, glyph);
            DrawTextW(
                dc,
                &mut hotkey.encode_utf16().collect::<Vec<_>>(),
                &mut r,
                DT_SINGLELINE | DT_VCENTER | DT_RIGHT,
            );
        }
        let _ = RestoreDC(dc, old);
        for f in [label, small, symbols] {
            let _ = DeleteObject(f.into());
        }
    }
}

unsafe extern "system" fn draw(
    h: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    _: usize,
    data: usize,
) -> LRESULT {
    match msg {
        WM_ERASEBKGND => return LRESULT(1),
        WM_ACTIVATE if w.0 as u16 == WA_INACTIVE as u16 => {
            let _ = PostMessageW(Some(h), CANCEL, WPARAM(0), LPARAM(0));
        }
        WM_PAINT => {
            let panel = &*(data as *const Panel);
            let (width, height) = panel.size;
            let mut ps = PAINTSTRUCT::default();
            let dc = BeginPaint(h, &mut ps);
            let buf = CreateCompatibleDC(Some(dc));
            let bmp = CreateCompatibleBitmap(dc, width, height);
            let old = SelectObject(buf, bmp.into());
            panel.paint(buf);
            let _ = BitBlt(dc, 0, 0, width, height, Some(buf), 0, 0, SRCCOPY);
            SelectObject(buf, old);
            let _ = DeleteObject(bmp.into());
            let _ = DeleteDC(buf);
            let _ = EndPaint(h, &ps);
            return LRESULT(0);
        }
        _ => {}
    }
    DefSubclassProc(h, msg, w, l)
}
struct Subclass(HWND);
impl Drop for Subclass {
    fn drop(&mut self) {
        unsafe {
            if GetCapture() == self.0 {
                let _ = ReleaseCapture();
            }
            let _ = RemoveWindowSubclass(self.0, Some(draw), 2);
            let _ = ShowWindow(self.0, SW_HIDE);
        }
    }
}

// Reuse the 32px PNG already obtained during the desktop scan. Looking up
// a shortcut again can block on its target (including network drives).
unsafe fn cached_icon(data: &str, scale: f32) -> Option<HICON> {
    use base64::{engine::general_purpose::STANDARD, Engine};
    let png = STANDARD
        .decode(data.strip_prefix("data:image/png;base64,")?)
        .ok()?;
    let size = (16. * scale).round() as i32;
    CreateIconFromResourceEx(&png, true, 0x30000, size, size, LR_DEFAULTCOLOR).ok()
}

pub(super) unsafe fn pick(
    h: HWND,
    host: HWND,
    at: POINT,
    commands: &BTreeMap<String, i32>,
    icon: &str,
) -> Result<i32> {
    let dpi = GetDpiForWindow(h).max(96) as f32 / 96.;
    let panel = Panel::for_icon(commands, dpi, icon);
    if panel.buttons.len() <= 1 {
        return Ok(MORE);
    }
    run(h, host, at, panel, "context.png")
}

pub(super) unsafe fn wallpaper(
    h: HWND,
    host: HWND,
    at: POINT,
    rows: &[library::Item],
) -> Result<i32> {
    let scale = GetDpiForWindow(h).max(96) as f32 / 96.;
    let px = |v: i32| (v as f32 * scale).round() as i32;
    let (dark, tint) = personalize();
    let mut buttons = Vec::with_capacity(rows.len());
    let mut rules = vec![];
    let mut y = 5;
    for (index, row) in rows.iter().enumerate() {
        if row.separator {
            rules.push(px(y + 4));
            y += 9;
        }
        buttons.push(Button {
            caption: row.label,
            glyph: row.glyph,
            code: index as i32 + 1,
            bounds: RECT {
                left: px(5),
                top: px(y),
                right: px(205),
                bottom: px(y + 35),
            },
            top: false,
        });
        y += 35;
    }
    let panel = Panel {
        file_icon: HICON::default(),
        buttons,
        rules,
        scale,
        size: (px(210), px(y + 5)),
        hot: Cell::new(None),
        dark,
        tint,
    };
    run(h, host, at, panel, "wallpaper-menu.png")
}

unsafe fn run(h: HWND, host: HWND, at: POINT, panel: Panel, _snapshot: &str) -> Result<i32> {
    let (width, height) = panel.size;
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    GetMonitorInfoW(MonitorFromPoint(at, MONITOR_DEFAULTTONEAREST), &mut info).ok()?;
    let area = info.rcWork;
    let x = if at.x + width > area.right {
        at.x - width
    } else {
        at.x
    }
    .max(area.left);
    let y = at.y.min(area.bottom - height).max(area.top);
    #[cfg(test)]
    {
        ensure!(
            x >= area.left && y >= area.top && x + width <= area.right && y + height <= area.bottom
        );
        let mem = CreateCompatibleDC(None);
        let bitmap = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        let dib = CreateDIBSection(Some(mem), &bitmap, DIB_RGB_COLORS, &mut bits, None, 0)?;
        let old = SelectObject(mem, dib.into());
        panel.paint(mem);
        let _ = GdiFlush();
        let bytes =
            std::slice::from_raw_parts(bits.cast::<u8>(), (width * height * 4) as usize).to_vec();
        SelectObject(mem, old);
        let _ = DeleteObject(dib.into());
        let _ = DeleteDC(mem);
        crate::desktop_test::save_png(
            &crate::config::data_dir()?.join(_snapshot),
            crate::gpu::Pixels {
                w: width as u32,
                h: height as u32,
                bytes,
            },
        )?;
    }
    let corner = DWMWCP_ROUND;
    let _ = DwmSetWindowAttribute(
        h,
        DWMWA_WINDOW_CORNER_PREFERENCE,
        (&corner as *const DWM_WINDOW_CORNER_PREFERENCE).cast(),
        4,
    );
    let dark = BOOL(panel.dark as i32);
    let _ = DwmSetWindowAttribute(
        h,
        DWMWA_USE_IMMERSIVE_DARK_MODE,
        (&dark as *const BOOL).cast(),
        4,
    );
    SetWindowSubclass(h, Some(draw), 2, (&panel as *const Panel) as usize).ok()?;
    let _guard = Subclass(h);
    let flags = if cfg!(test) {
        SWP_SHOWWINDOW | SWP_NOACTIVATE
    } else {
        SWP_SHOWWINDOW
    };
    SetWindowPos(h, Some(HWND_TOPMOST), x, y, width, height, flags)?;
    let _ = UpdateWindow(h);
    if !cfg!(test) {
        let _ = SetForegroundWindow(h);
        let _ = SetFocus(Some(h));
        let _ = SetCapture(h);
    }
    ensure!(SetTimer(Some(h), 2, if cfg!(test) { 180 } else { 750 }, None) != 0);
    let mut down = None;
    let mut msg = MSG::default();
    let mut selected = 0;
    while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
        let mut hot = panel.hot.get();
        match msg.message {
            CANCEL | WM_CLOSE | WM_CANCELMODE => break,
            WM_TIMER if cfg!(test) || !IsWindow(Some(host)).as_bool() => break,
            WM_MOUSEMOVE => hot = panel.hit(msg.lParam),
            WM_LBUTTONDOWN | WM_RBUTTONDOWN => {
                down = panel.hit(msg.lParam);
                if down.is_none() {
                    break;
                }
            }
            WM_LBUTTONUP | WM_RBUTTONUP => {
                if let Some(index) = down.filter(|_| down == panel.hit(msg.lParam)) {
                    selected = panel.buttons[index].code;
                }
                break;
            }
            WM_KEYDOWN | WM_SYSKEYDOWN => {
                let n = panel.buttons.len();
                match VIRTUAL_KEY(msg.wParam.0 as u16) {
                    VK_ESCAPE => break,
                    VK_F10 => {
                        selected = MORE;
                        break;
                    }
                    VK_RETURN | VK_SPACE => {
                        if let Some(i) = hot {
                            selected = panel.buttons[i].code;
                        }
                        break;
                    }
                    VK_LEFT | VK_UP => hot = Some(hot.map_or(n - 1, |i| (i + n - 1) % n)),
                    VK_RIGHT | VK_DOWN | VK_TAB => hot = Some(hot.map_or(0, |i| (i + 1) % n)),
                    _ => {}
                }
            }
            _ => {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        if hot != panel.hot.replace(hot) {
            let _ = InvalidateRect(Some(h), None, false);
        }
    }
    let _ = KillTimer(Some(h), 2);
    Ok(selected)
}

// The shell exposes rename as a request for its host to start an inline edit.
// Keep the existing extension, then let Explorer perform the undoable rename.
pub(super) unsafe fn rename(
    h: HWND,
    host: HWND,
    item: &IShellItem,
    path: &Path,
) -> Result<Outcome> {
    let is_dir = path.is_dir();
    let stem = if is_dir {
        path.file_name()
    } else {
        path.file_stem()
    }
    .context("缺少文件名")?
    .to_string_lossy();
    let dpi = GetDpiForWindow(h).max(96) as f32 / 96.;
    let mut r = RECT::default();
    GetWindowRect(h, &mut r)?;
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut info).ok()?;
    let area = info.rcWork;
    let width = (WIDTH as f32 * dpi) as i32;
    let height = (40. * dpi) as i32;
    SetWindowPos(
        h,
        Some(HWND_TOPMOST),
        r.left.min(area.right - width).max(area.left),
        r.top.min(area.bottom - height).max(area.top),
        width,
        height,
        SWP_SHOWWINDOW,
    )?;
    let _ = SetForegroundWindow(h);
    let edit = crate::native::Editor::new(h, "rename", [6., 6., 318., 28.], &stem)?;
    ensure!(SetTimer(Some(h), 3, 250, None) != 0);
    let mut msg = MSG::default();
    let mut value = String::new();
    while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
        if msg.message == WM_KEYDOWN {
            if msg.wParam.0 == VK_ESCAPE.0 as usize {
                break;
            }
            if msg.wParam.0 == VK_RETURN.0 as usize {
                value = edit.text().trim().to_owned();
                break;
            }
        }
        if msg.message == WM_CLOSE || msg.message == CANCEL || GetForegroundWindow() != h {
            break;
        }
        let _ = TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }
    drop(edit);
    let _ = ShowWindow(h, SW_HIDE);
    if value.is_empty() || value == stem {
        return Ok(Outcome::Dismissed);
    }
    ensure!(
        !value.contains(['\\', '/', ':', '?', '*', '"', '<', '>', '|']) && !value.ends_with('.'),
        "文件名无效"
    );
    if !is_dir {
        if let Some(ext) = path.extension() {
            value.push('.');
            value.push_str(&ext.to_string_lossy());
        }
    }
    let op: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_INPROC_SERVER)?;
    op.SetOwnerWindow(host)?;
    op.SetOperationFlags(FOF_ALLOWUNDO | FOFX_ADDUNDORECORD)?;
    // Keep an identity handle across a collision dialog. Explorer can change
    // the final filename and shortcuts must stay shortcuts.
    use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
    use windows::Win32::Storage::FileSystem::*;
    let identity = std::fs::OpenOptions::new()
        .access_mode(0)
        .custom_flags((FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT).0)
        .open(path)
        .ok();
    let requested = path.with_file_name(&value);
    op.RenameItem(item, &HSTRING::from(value), None)?;
    op.PerformOperations()?;
    if op.GetAnyOperationsAborted()?.as_bool() {
        return Ok(Outcome::Dismissed);
    }
    let actual = identity
        .and_then(|f| {
            let mut buf = vec![0u16; 32768];
            let n = GetFinalPathNameByHandleW(
                HANDLE(f.as_raw_handle()),
                &mut buf,
                FILE_NAME_NORMALIZED,
            ) as usize;
            if n == 0 || n >= buf.len() {
                return None;
            }
            let name = String::from_utf16_lossy(&buf[..n]);
            let name = Path::new(&name).file_name()?;
            Some(path.with_file_name(name))
        })
        .unwrap_or(requested);
    if actual != path && actual.exists() {
        return Ok(Outcome::Renamed {
            from: path.into(),
            to: actual,
        });
    }
    Ok(Outcome::Rescan)
}

#[test]
#[ignore = "measures the first compact-menu frame for a temporary shortcut on Windows"]
fn shortcut_first_frame() -> Result<()> {
    use std::time::Instant;
    let _runtime = crate::Runtime::new()?;
    let path = std::path::absolute(crate::config::data_dir()?.join("StarDesk Menu Test.lnk"))?;
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        link.SetPath(&HSTRING::from(std::env::current_exe()?.as_os_str()))?;
        let file: IPersistFile = link.cast()?;
        file.Save(&HSTRING::from(path.as_os_str()), true)?;
    }
    let icon = crate::apps::shell_icon(&path).context("Missing cached PNG")?;
    for _ in 0..6 {
        let path = path.clone();
        let icon = icon.clone();
        let start = Instant::now();
        std::thread::spawn(move || -> Result<()> {
            unsafe {
                OleInitialize(None)?;
                {
                    let path = std::path::absolute(path)?;
                    let meta = path.metadata()?;
                    let item: IShellItem =
                        SHCreateItemFromParsingName(&HSTRING::from(path.as_os_str()), None)?;
                    let owner = Owner::at(POINT::default())?;
                    let (_menu, actions) = quick_menu(&item, &path, meta.is_dir())?;
                    ensure!(actions.contains_key("open") && actions.contains_key("properties"));
                    let dpi = GetDpiForWindow(owner.0).max(96) as f32 / 96.;
                    let panel = Panel::for_icon(&actions, dpi, &icon);
                    ensure!(!panel.file_icon.is_invalid());
                    let prepared = start.elapsed();
                    let dc = GetDC(Some(owner.0));
                    let mem = CreateCompatibleDC(Some(dc));
                    let bitmap = CreateCompatibleBitmap(dc, panel.size.0, panel.size.1);
                    let old = SelectObject(mem, bitmap.into());
                    panel.paint(mem);
                    let _ = GdiFlush();
                    println!(
                        "shortcut menu prepared {prepared:.1?}, painted {:.1?}",
                        start.elapsed()
                    );
                    SelectObject(mem, old);
                    let _ = DeleteObject(bitmap.into());
                    let _ = DeleteDC(mem);
                    ReleaseDC(Some(owner.0), dc);
                }
                OleUninitialize();
            }
            Ok(())
        })
        .join()
        .unwrap()?;
    }
    Ok(())
}
