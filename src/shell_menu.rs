//! Show Explorer's menu on its own STA. TrackPopupMenu runs a nested message
//! loop and must not stall the wallpaper decoder or the manager's render loop.
mod flyout;
mod library;
use anyhow::{ensure, Context, Result};
pub(crate) use library::reveal;
pub use library::wallpaper;
use std::{collections::BTreeMap, path::Path, sync::mpsc};
use windows::{
    core::{w, Interface, HSTRING, PCSTR, PCWSTR},
    Win32::{
        Foundation::*,
        System::Ole::{OleInitialize, OleUninitialize},
        UI::{Shell::*, WindowsAndMessaging::*},
    },
};

pub enum Outcome {
    Dismissed,
    Rescan,
    Renamed {
        from: std::path::PathBuf,
        to: std::path::PathBuf,
    },
    Wallpaper {
        action: &'static str,
        id: String,
    },
}
pub type Pending = mpsc::Receiver<Result<Outcome>>;
#[test]
fn default_menu_tracks_windows_build() {
    use crate::config::{Config, MenuStyle};
    let config: Config = serde_json::from_str("{}").unwrap();
    assert!(!config.system_accent);
    assert_eq!(config.menu_style, MenuStyle::Auto);
    assert!(!config.menu_style.compact(7601) && !config.menu_style.compact(19045));
    assert!(config.menu_style.compact(22000) && config.menu_style.compact(26300));
    assert!(MenuStyle::Compact.compact(19045));
    assert!(!MenuStyle::Classic.compact(26300));
}
pub fn compact(style: crate::config::MenuStyle) -> bool {
    use windows::Win32::System::SystemInformation::*;
    static BUILD: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    style.compact(*BUILD.get_or_init(|| unsafe {
        let mut version = OSVERSIONINFOW {
            dwOSVersionInfoSize: size_of::<OSVERSIONINFOW>() as u32,
            ..Default::default()
        };
        GetVersionExW(&mut version).map_or(0, |()| version.dwBuildNumber)
    }))
}
unsafe fn verbs(menu: HMENU, shell: &IContextMenu) -> BTreeMap<String, i32> {
    let mut commands = BTreeMap::new();
    for i in 0..GetMenuItemCount(Some(menu)) {
        let id = GetMenuItemID(menu, i);
        if !(1..=0x7fff).contains(&id)
            || GetMenuState(menu, id, MF_BYCOMMAND) & (MF_DISABLED | MF_GRAYED).0 != 0
        {
            continue;
        }
        let mut buf = [0u16; 256];
        if shell
            .GetCommandString(
                (id - 1) as usize,
                GCS_VERBW,
                None,
                windows::core::PSTR(buf.as_mut_ptr().cast()),
                buf.len() as u32,
            )
            .is_ok()
        {
            let name = String::from_utf16_lossy(
                &buf[..buf.iter().position(|c| *c == 0).unwrap_or(buf.len())],
            );
            if !name.is_empty() {
                commands.insert(name.to_ascii_lowercase(), id as i32);
            }
        }
    }
    commands
}

pub fn open(
    main: HWND,
    host: HWND,
    entry: &crate::apps::Entry,
    at: POINT,
    extended: bool,
    style: crate::config::MenuStyle,
) -> Result<Pending> {
    let host = host.0 as usize;
    let path = entry.path.clone();
    let icon = (compact(style) && !extended).then(|| entry.icon.clone());
    on_menu_thread(main, move || unsafe {
        show(HWND(host as _), &path, at, extended, icon.as_deref())
    })
}

fn on_menu_thread(
    main: HWND,
    choose: impl FnOnce() -> Result<Outcome> + Send + 'static,
) -> Result<Pending> {
    let (tx, rx) = mpsc::channel();
    let main = main.0 as usize;
    std::thread::Builder::new()
        .name("Explorer menu".into())
        .spawn(move || {
            let result = unsafe {
                OleInitialize(None)
                    .map_err(anyhow::Error::from)
                    .and_then(|()| {
                        let result = choose();
                        OleUninitialize();
                        result
                    })
            };
            if tx.send(result.context("右键菜单操作失败")).is_ok() {
                crate::wake(main);
            }
        })?;
    Ok(rx)
}

struct Owner(HWND);
impl Owner {
    unsafe fn at(at: POINT) -> Result<Self> {
        Ok(Self(CreateWindowExW(
            WS_EX_TOOLWINDOW,
            w!("STATIC"),
            None,
            WS_POPUP | WS_CLIPCHILDREN,
            at.x,
            at.y,
            1,
            1,
            None,
            None,
            None,
            None,
        )?))
    }
    unsafe fn track(&self, menu: HMENU, at: POINT) -> Result<i32> {
        #[cfg(test)]
        {
            unsafe extern "system" fn cancel(_: HWND, _: u32, _: usize, _: u32) {
                let _ = EndMenu();
            }
            ensure!(SetTimer(Some(self.0), 1, 180, Some(cancel)) != 0);
        }
        #[cfg(not(test))]
        let _ = SetForegroundWindow(self.0);
        Ok(TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON,
            at.x,
            at.y,
            None,
            self.0,
            None,
        )
        .0)
    }
}
impl Drop for Owner {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.0);
        }
    }
}
struct Menu(HMENU);
impl Drop for Menu {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyMenu(self.0);
        }
    }
}

// Shell handlers populate submenus lazily and may draw their own entries.
unsafe extern "system" fn forward(
    h: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    _: usize,
    data: usize,
) -> LRESULT {
    if matches!(
        msg,
        WM_INITMENUPOPUP | WM_DRAWITEM | WM_MEASUREITEM | WM_MENUCHAR
    ) {
        let menu = &*(data as *const IContextMenu);
        if let Ok(handler) = menu.cast::<IContextMenu3>() {
            let mut value = LRESULT(0);
            if handler.HandleMenuMsg2(msg, w, l, Some(&mut value)).is_ok() {
                return value;
            }
        } else if let Ok(handler) = menu.cast::<IContextMenu2>() {
            if handler.HandleMenuMsg(msg, w, l).is_ok() {
                return LRESULT((msg != WM_INITMENUPOPUP) as isize);
            }
        }
    }
    DefSubclassProc(h, msg, w, l)
}

// Each menu owns its own verb offsets. Never carry a numeric command from
// the quick query into a new IContextMenu (including after Shift+right-click).
struct ExplorerMenu {
    menu: Menu,
    shell: IContextMenu,
    commands: BTreeMap<String, i32>,
}

impl ExplorerMenu {
    unsafe fn query(item: &IShellItem, flags: u32) -> Result<Self> {
        let shell: IContextMenu = item
            .BindToHandler(None, &BHID_SFUIObject)
            .context("无法取得资源管理器菜单")?;
        let menu = Menu(CreatePopupMenu()?);
        shell
            .QueryContextMenu(menu.0, 0, 1, 0x7fff, flags | CMF_CANRENAME)
            .ok()
            .context("无法读取菜单项")?;
        ensure!(GetMenuItemCount(Some(menu.0)) > 0, "没有可用操作");
        let commands = verbs(menu.0, &shell);
        Ok(Self {
            menu,
            shell,
            commands,
        })
    }
}

// CMF_DEFAULTONLY avoids building the full extension menu. Extra actions use
// negative IDs outside the Shell range until the user actually selects one.
const DEFERRED: [(&str, i32); 6] = [
    ("opencontaining", -3),
    ("copyaspath", -4),
    ("windows.modernshare", -5),
    ("pintohomefile", -6),
    ("pintohome", -7),
    ("toggle_start", -8),
];

fn compact_actions(
    commands: &BTreeMap<String, i32>,
    path: &Path,
    directory: bool,
    can_rename: bool,
    modern: bool,
) -> BTreeMap<String, i32> {
    let mut actions = commands.clone();
    if can_rename {
        actions.insert("rename".into(), flyout::RENAME);
    }
    let ext = crate::wallpaper::extension(path);
    for (verb, id) in DEFERRED {
        let offer = match verb {
            "opencontaining" => ext == "lnk",
            "copyaspath" => true,
            "windows.modernshare" | "pintohomefile" => modern && !directory,
            "pintohome" => modern && directory,
            "toggle_start" => {
                modern
                    && (directory || matches!(ext.as_str(), "exe" | "lnk"))
                    && !commands.contains_key("pintostartscreen")
                    && !commands.contains_key("unpinfromstart")
            }
            _ => false,
        };
        if offer {
            actions.entry(verb.into()).or_insert(id);
        }
    }
    actions
}

fn resolve_deferred(code: i32, commands: &BTreeMap<String, i32>) -> i32 {
    let Some(&(verb, _)) = DEFERRED.iter().find(|(_, id)| *id == code) else {
        return flyout::MORE;
    };
    let found = if verb == "toggle_start" {
        commands
            .get("pintostartscreen")
            .or_else(|| commands.get("unpinfromstart"))
    } else {
        commands.get(verb)
    };
    // Some file types or policies suppress individual commands. Offer the
    // real Explorer menu in that case, never substitute another action.
    found.copied().unwrap_or(flyout::MORE)
}

unsafe fn quick_menu(
    item: &IShellItem,
    path: &Path,
    directory: bool,
) -> Result<(ExplorerMenu, BTreeMap<String, i32>)> {
    let short = ExplorerMenu::query(item, CMF_DEFAULTONLY)?;
    let can_rename = item
        .GetAttributes(windows::Win32::System::SystemServices::SFGAO_CANRENAME)
        .is_ok_and(|flags| flags.0 != 0);
    let actions = compact_actions(
        &short.commands,
        path,
        directory,
        can_rename,
        compact(crate::config::MenuStyle::Auto),
    );
    Ok((short, actions))
}

unsafe fn show(
    host: HWND,
    path: &Path,
    at: POINT,
    extended: bool,
    icon: Option<&str>,
) -> Result<Outcome> {
    // Keep the .lnk itself. Resolving it here would act on the target instead.
    let path = std::path::absolute(path)?;
    let meta = path.metadata().context("目标已移动或删除，请重新扫描")?;
    let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(path.as_os_str()), None)
        .context("无法解析文件路径")?;
    let owner = Owner::at(at)?;
    let mut selected = flyout::MORE;
    let mut quick = None;
    if let Some(icon) = icon {
        if let Ok((short, actions)) = quick_menu(&item, &path, meta.is_dir()) {
            let result = flyout::pick(owner.0, host, at, &actions, icon);
            #[cfg(test)]
            ensure!(matches!(result, Ok(0)), "精简菜单未能正确显示或取消");
            selected = result.unwrap_or(flyout::MORE);
            if selected == 0 {
                return Ok(Outcome::Dismissed);
            }
            if selected == flyout::RENAME {
                ensure!(IsWindow(Some(host)).as_bool());
                return flyout::rename(owner.0, host, &item, &path);
            }
            if selected > 0 {
                quick = Some(short);
            }
        }
    }
    let ExplorerMenu {
        shell,
        menu,
        commands,
    } = match quick {
        Some(short) => short,
        None => {
            let flags = if extended {
                CMF_EXTENDEDVERBS
            } else {
                CMF_NORMAL
            };
            let full = ExplorerMenu::query(&item, flags)?;
            selected = resolve_deferred(selected, &full.commands);
            full
        }
    };
    if selected == flyout::MORE {
        // Owner and shell live on this thread. Remove the subclass before invoking
        // any verb and before the borrowed interface leaves scope.
        SetWindowSubclass(
            owner.0,
            Some(forward),
            1,
            (&shell as *const IContextMenu) as usize,
        )
        .ok()
        .context("无法连接菜单窗口")?;
        selected = owner.track(menu.0, at)?;
        let _ = RemoveWindowSubclass(owner.0, Some(forward), 1);
    }
    if selected == 0 || cfg!(test) {
        return Ok(Outcome::Dismissed);
    }
    ensure!(IsWindow(Some(host)).as_bool());
    if commands.get("rename") == Some(&selected) {
        return flyout::rename(owner.0, host, &item, &path);
    }
    if commands.get("open") == Some(&selected) && IsUserAnAdmin().as_bool() {
        crate::desktop_icons::open_from_explorer(&path)?;
        return Ok(Outcome::Dismissed);
    }
    ensure!((1..=0x7fff).contains(&selected));
    let offset = (selected - 1) as usize;
    let info = CMINVOKECOMMANDINFOEX {
        cbSize: size_of::<CMINVOKECOMMANDINFOEX>() as u32,
        fMask: SEE_MASK_UNICODE
            | SEE_MASK_NOASYNC
            | CMIC_MASK_PTINVOKE
            | if extended { CMIC_MASK_SHIFT_DOWN } else { 0 },
        hwnd: host,
        lpVerb: PCSTR(offset as _),
        lpVerbW: PCWSTR(offset as _),
        nShow: SW_SHOWNORMAL.0,
        ptInvoke: at,
        ..Default::default()
    };
    if let Err(e) = shell.InvokeCommand((&info as *const CMINVOKECOMMANDINFOEX).cast()) {
        if e.code() == ERROR_CANCELLED.to_hresult() {
            return Ok(Outcome::Dismissed);
        }
        return Err(e.into());
    }
    if ["copy", "cut", "copyaspath"]
        .iter()
        .any(|key| commands.get(*key) == Some(&selected))
    {
        let _ = windows::Win32::System::Ole::OleFlushClipboard();
        return Ok(Outcome::Dismissed);
    }
    Ok(Outcome::Rescan)
}

#[test]
fn compact_selection_never_reuses_an_offset_in_another_menu() {
    let base = BTreeMap::from([("open".into(), 17), ("copy".into(), 18)]);
    let link = compact_actions(&base, Path::new("App.LNK"), false, true, true);
    assert_eq!(link["open"], 17);
    assert_eq!(link["rename"], flyout::RENAME);
    let full = BTreeMap::from([
        ("delete".into(), 17),
        ("opencontaining".into(), 52),
        ("unpinfromstart".into(), 18),
        ("copyaspath".into(), 21),
    ]);
    assert_eq!(resolve_deferred(link["opencontaining"], &full), 52);
    assert_eq!(resolve_deferred(link["copyaspath"], &full), 21);
    assert_eq!(resolve_deferred(link["toggle_start"], &full), 18);
    assert_eq!(
        resolve_deferred(link["windows.modernshare"], &full),
        flyout::MORE
    );
    assert_eq!(resolve_deferred(flyout::MORE, &full), flyout::MORE);
    let folder = compact_actions(&base, Path::new("Folder"), true, false, true);
    assert!(!folder.contains_key("opencontaining") && !folder.contains_key("pintohomefile"));
    assert!(folder.contains_key("pintohome") && !folder.contains_key("rename"));
    let file = compact_actions(&base, Path::new("test.txt"), false, true, true);
    assert!(!file.contains_key("toggle_start") && !file.contains_key("runas"));
}
