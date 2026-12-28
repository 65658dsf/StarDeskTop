//! Global bindings are opt-in. No keyboard hook or background key logging.
mod recorder;
use crate::config::Studio;
use anyhow::{bail, ensure, Context, Result};
pub use recorder::Recorder;
use std::collections::BTreeSet;
use windows::Win32::{Foundation::HWND, UI::Input::KeyboardAndMouse::*};

pub const ACTIONS: [(&str, &str, &str); 6] = [
    ("prev", "上一张壁纸", "Ctrl+Alt+B"),
    ("next", "下一张壁纸", "Ctrl+Alt+N"),
    ("random", "随机切换", "Ctrl+Alt+R"),
    ("pause", "暂停或继续桌面壁纸", "Ctrl+Alt+P"),
    ("hide", "显示或隐藏组件", "Ctrl+Alt+H"),
    ("cycle", "下一个桌面方案", "Ctrl+Alt+S"),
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
    ACTIONS.get(id.checked_sub(FIRST)? as usize).map(|a| a.0)
}
pub fn clear(hwnd: HWND) {
    for i in 0..ACTIONS.len() {
        unsafe {
            let _ = UnregisterHotKey(Some(hwnd), FIRST + i as i32);
        }
    }
}
fn chords(studio: &Studio) -> Result<Vec<(HOT_KEY_MODIFIERS, u32)>> {
    let mut seen = BTreeSet::new();
    let mut keys = vec![];
    for i in 0..ACTIONS.len() {
        let key = binding(studio, i);
        let (mods, vk) = parse(key)?;
        ensure!(seen.insert((mods.0, vk)), "快捷键 {key} 已用于其他操作");
        keys.push((mods, vk));
    }
    Ok(keys)
}
pub fn validate(studio: &Studio) -> Result<()> {
    chords(studio).map(|_| ())
}
pub fn register(hwnd: HWND, studio: &Studio) -> Result<()> {
    let keys = chords(studio)?;
    if cfg!(test) {
        return Ok(());
    }
    clear(hwnd);
    if !studio.hotkeys {
        return Ok(());
    }
    for (i, (mods, vk)) in keys.into_iter().enumerate() {
        if unsafe { RegisterHotKey(Some(hwnd), FIRST + i as i32, mods, vk) }.is_err() {
            clear(hwnd);
            bail!("快捷键 {} 不可用，可能被其他应用占用", binding(studio, i));
        }
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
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
