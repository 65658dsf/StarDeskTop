//! Desktop bindings use RegisterHotKey. Optional Windows overrides live in utility/keys.
mod recorder;
use crate::config::{Studio, Utilities};
use anyhow::{bail, ensure, Context, Result};
pub use recorder::Recorder;
use std::collections::BTreeSet;
use windows::Win32::{Foundation::HWND, UI::Input::KeyboardAndMouse::*};

pub const CLIPBOARD: usize = 6;
pub const SNIP: usize = 7;
pub const VIDEO: usize = 8;
pub const ACTIONS: [(&str, &str, &str); 9] = [
    ("prev", "上一张壁纸", "Ctrl+Alt+B"),
    ("next", "下一张壁纸", "Ctrl+Alt+N"),
    ("random", "随机切换", "Ctrl+Alt+R"),
    ("pause", "暂停或继续桌面壁纸", "Ctrl+Alt+P"),
    ("hide", "显示或隐藏组件", "Ctrl+Alt+H"),
    ("cycle", "下一个桌面方案", "Ctrl+Alt+S"),
    ("clipboard", "剪贴板历史", "Win+V"),
    ("snip", "截图选区", "Win+Shift+S"),
    ("record", "录屏选区", "Win+Shift+R"),
];
pub(crate) const FIRST: i32 = 0x4300;
pub fn binding(settings: &Studio, index: usize) -> &str {
    let (name, _, default) = ACTIONS[index];
    settings
        .bindings
        .get(name)
        .map(String::as_str)
        .unwrap_or(default)
}
fn parse(value: &str) -> Result<(HOT_KEY_MODIFIERS, u32)> {
    let mut parts = value
        .split('+')
        .map(|s| s.trim().to_ascii_uppercase())
        .collect::<Vec<_>>();
    let raw = parts.pop().context("请输入快捷键")?;
    let mut modifiers = MOD_NOREPEAT;
    for m in parts {
        let next = match m.as_str() {
            "CTRL" | "CONTROL" => MOD_CONTROL,
            "ALT" => MOD_ALT,
            "SHIFT" => MOD_SHIFT,
            "WIN" => MOD_WIN,
            _ => bail!("修饰键可用 Ctrl、Alt、Shift、Win"),
        };
        ensure!(!modifiers.contains(next), "修饰键重复");
        modifiers |= next;
    }
    ensure!(
        modifiers.contains(MOD_CONTROL)
            || modifiers.contains(MOD_ALT)
            || modifiers.contains(MOD_WIN),
        "至少使用 Ctrl、Alt 或 Win 中的一种"
    );
    let key = match raw.as_str() {
        "LEFT" => VK_LEFT.0 as u32,
        "RIGHT" => VK_RIGHT.0 as u32,
        "UP" => VK_UP.0 as u32,
        "DOWN" => VK_DOWN.0 as u32,
        "SPACE" => VK_SPACE.0 as u32,
        s if s.len() == 1 && s.as_bytes()[0].is_ascii_alphanumeric() => s.as_bytes()[0] as u32,
        s if s.starts_with('F') => {
            let n: u32 = s[1..].parse().context("可用 F1 到 F11")?;
            ensure!((1..=11).contains(&n), "可用 F1 到 F11");
            VK_F1.0 as u32 + n - 1
        }
        _ => bail!("主键可用字母、数字、方向键、Space 或 F1 到 F11"),
    };
    Ok((modifiers, key))
}
pub fn action(id: i32) -> Option<&'static str> {
    ACTIONS[..CLIPBOARD]
        .get(id.checked_sub(FIRST)? as usize)
        .map(|a| a.0)
}
pub fn tool_index(id: i32) -> Option<usize> {
    let i = id.checked_sub(FIRST)? as usize;
    (CLIPBOARD..ACTIONS.len()).contains(&i).then_some(i)
}
pub fn tool_enabled(options: Utilities, i: usize) -> bool {
    match i {
        CLIPBOARD => options.clipboard,
        SNIP | VIDEO => options.snip,
        _ => false,
    }
}
pub fn is_default(studio: &Studio, i: usize) -> bool {
    parse(binding(studio, i)).ok() == parse(ACTIONS[i].2).ok()
}
fn clear_range(hwnd: HWND, range: std::ops::Range<usize>) {
    for i in range {
        unsafe {
            let _ = UnregisterHotKey(Some(hwnd), FIRST + i as i32);
        }
    }
}
pub fn clear(hwnd: HWND) {
    clear_range(hwnd, 0..ACTIONS.len());
}
fn checked_chord(i: usize, key: &str) -> Result<(HOT_KEY_MODIFIERS, u32)> {
    let pair = parse(key)?;
    if i >= CLIPBOARD {
        ensure!(
            pair.0 != MOD_NOREPEAT | MOD_CONTROL || !matches!(pair.1, 0x43 | 0x56 | 0x58),
            "请保留 Ctrl+C、Ctrl+V 和 Ctrl+X 用于复制、粘贴和剪切"
        );
    }
    // Even after rebinding, the original Windows chords are consumed while
    // the corresponding tool is enabled. Never assign them to another action.
    for (j, (_, title, default)) in ACTIONS.iter().enumerate().skip(CLIPBOARD) {
        ensure!(
            i == j || pair != parse(default)?,
            "该组合键由「{title}」保留"
        );
    }
    Ok(pair)
}
fn chords(studio: &Studio) -> Result<Vec<(HOT_KEY_MODIFIERS, u32)>> {
    let mut seen = BTreeSet::new();
    let mut keys = vec![];
    for i in 0..ACTIONS.len() {
        let key = binding(studio, i);
        let (mods, vk) = checked_chord(i, key)?;
        ensure!(seen.insert((mods.0, vk)), "快捷键 {key} 已用于其他操作");
        keys.push((mods, vk));
    }
    Ok(keys)
}
pub fn validate(studio: &Studio) -> Result<()> {
    chords(studio).map(|_| ())
}
pub fn register(hwnd: HWND, studio: &Studio) -> Result<()> {
    register_range(hwnd, studio, 0..CLIPBOARD, |_| studio.hotkeys)
}
pub fn register_tools(hwnd: HWND, studio: &Studio, options: Utilities) -> Result<()> {
    // Only the reserved Windows defaults require the low-level filter.
    // RegisterHotKey checks ownership of all user-defined combinations.
    register_range(hwnd, studio, CLIPBOARD..ACTIONS.len(), |i| {
        tool_enabled(options, i) && !is_default(studio, i)
    })
}
fn register_range(
    hwnd: HWND,
    studio: &Studio,
    range: std::ops::Range<usize>,
    enabled: impl Fn(usize) -> bool,
) -> Result<()> {
    let keys = chords(studio)?;
    if cfg!(test) {
        return Ok(());
    }
    clear_range(hwnd, range.clone());
    for i in range.clone().filter(|i| enabled(*i)) {
        let (mods, vk) = keys[i];
        if unsafe { RegisterHotKey(Some(hwnd), FIRST + i as i32, mods, vk) }.is_err() {
            clear_range(hwnd, range);
            bail!("快捷键 {} 不可用，可能被其他应用占用", binding(studio, i));
        }
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tool_shortcuts_are_independent_and_reserve_system_defaults() -> Result<()> {
        let mut s = Studio::default();
        let options = Utilities {
            snip: true,
            ..Default::default()
        };
        assert!(!tool_enabled(options, CLIPBOARD));
        for i in [SNIP, VIDEO] {
            let id = FIRST + i as i32;
            assert!(tool_enabled(options, i));
            assert_eq!(tool_index(id), Some(i));
            assert!(action(id).is_none());
            assert!(is_default(&s, i));
        }
        for key in [
            "Ctrl+V",
            "Ctrl+C",
            "Ctrl+X",
            "Win+V",
            "Shift+Win+R",
            "Ctrl+Alt+R",
        ] {
            s.bindings.insert("snip".into(), key.into());
            assert!(validate(&s).is_err());
        }
        s.bindings.insert("snip".into(), "Ctrl+Shift+J".into());
        assert!(!is_default(&s, SNIP));
        validate(&s)?;
        s.bindings.insert("record".into(), "Shift+Ctrl+J".into());
        assert!(validate(&s).is_err());
        Ok(())
    }
    #[test]
    fn bindings_require_modifiers_and_unique_chords() {
        let mut s = Studio::default();
        assert!(register(HWND::default(), &s).is_ok());
        for bad in ["Q", "Shift+1", "Alt+F12", "Ctrl++P", "Ctrl+Ctrl+F4"] {
            assert!(parse(bad).is_err());
        }
        assert!(parse("Alt + Shift + Left").is_ok());
        s.bindings.insert("prev".into(), "Alt+ctrl+n".into());
        assert!(register(HWND::default(), &s).is_err());
        assert_eq!(action(FIRST + 2), Some("random"));
        assert_eq!(action(FIRST - 1), None);
    }
}
