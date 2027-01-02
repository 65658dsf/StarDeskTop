//! Only receives key messages addressed to the focused manager. No keyboard hook.
use super::*;

const MODIFIERS: [(HOT_KEY_MODIFIERS, &str); 4] = [
    (MOD_WIN, "Win"),
    (MOD_CONTROL, "Ctrl"),
    (MOD_ALT, "Alt"),
    (MOD_SHIFT, "Shift"),
];

fn modifier(key: VIRTUAL_KEY) -> Option<HOT_KEY_MODIFIERS> {
    match key {
        VK_CONTROL | VK_LCONTROL | VK_RCONTROL => Some(MOD_CONTROL),
        VK_MENU | VK_LMENU | VK_RMENU => Some(MOD_ALT),
        VK_SHIFT | VK_LSHIFT | VK_RSHIFT => Some(MOD_SHIFT),
        VK_LWIN | VK_RWIN => Some(MOD_WIN),
        _ => None,
    }
}

fn held_modifiers() -> HOT_KEY_MODIFIERS {
    let mut flags = HOT_KEY_MODIFIERS::default();
    // GetKeyState follows this thread's message queue, including modifiers
    // that were already held when the user clicked Change.
    if !unsafe { GetFocus() }.0.is_null() {
        for vk in [VK_CONTROL, VK_MENU, VK_SHIFT, VK_LWIN, VK_RWIN] {
            if unsafe { GetKeyState(vk.0 as i32) } < 0 {
                flags |= modifier(vk).unwrap();
            }
        }
    }
    flags
}

fn key_name(key: VIRTUAL_KEY) -> Option<String> {
    match key {
        VK_LEFT => Some("Left".into()),
        VK_RIGHT => Some("Right".into()),
        VK_UP => Some("Up".into()),
        VK_DOWN => Some("Down".into()),
        VK_SPACE => Some("Space".into()),
        VIRTUAL_KEY(0x30..=0x39 | 0x41..=0x5a) => Some((key.0 as u8 as char).to_string()),
        _ if (VK_F1.0..=VK_F11.0).contains(&key.0) => Some(format!("F{}", key.0 - VK_F1.0 + 1)),
        _ => None,
    }
}

fn label(held: HOT_KEY_MODIFIERS, main: Option<&str>) -> String {
    MODIFIERS
        .iter()
        .filter_map(|(flag, name)| held.contains(*flag).then_some(*name))
        .chain(main)
        .collect::<Vec<_>>()
        .join("+")
}

pub struct Recorder {
    pub index: usize,
    pub value: String,
    pub issue: Option<String>,
    complete: bool,
    held: HOT_KEY_MODIFIERS,
}

impl Recorder {
    pub fn new(index: usize) -> Result<Self> {
        ensure!(index < ACTIONS.len(), "未知快捷键");
        let held = held_modifiers();
        Ok(Self {
            index,
            value: label(held, None),
            issue: None,
            complete: false,
            held,
        })
    }

    pub fn ready(&self) -> bool {
        self.complete && self.issue.is_none()
    }

    pub fn blur(&mut self) {
        self.held = HOT_KEY_MODIFIERS::default();
        if !self.complete {
            self.value.clear();
            self.issue = None;
        }
    }

    pub fn reset(&mut self, studio: &Studio) {
        self.set(studio, ACTIONS[self.index].2.to_owned());
    }

    pub fn registered(&mut self, studio: &Studio, id: i32) {
        if let Some(index) = id
            .checked_sub(FIRST)
            .map(|i| i as usize)
            .filter(|&i| i < ACTIONS.len())
        {
            self.set(studio, binding(studio, index).to_owned());
        }
    }

    pub fn system_chord(&mut self, studio: &Studio, index: usize) {
        self.set(studio, ACTIONS[index].2.to_owned());
    }

    fn set(&mut self, studio: &Studio, value: String) {
        self.complete = true;
        self.value = value;
        self.issue = match checked_chord(self.index, &self.value) {
            Err(e) => Some(e.to_string()),
            Ok(chord) => ACTIONS
                .iter()
                .enumerate()
                .find(|(i, _)| *i != self.index && parse(binding(studio, *i)).ok() == Some(chord))
                .map(|(_, (_, name, _))| format!("已用于「{name}」，请换一组按键")),
        };
    }

    pub fn update(&mut self, studio: &Studio, key: VIRTUAL_KEY, down: bool) {
        if let Some(flag) = modifier(key) {
            if down {
                self.held |= flag;
                self.complete = false;
                self.issue = None;
            } else {
                self.held.0 &= !flag.0;
            }
            if !self.complete && self.issue.is_none() {
                self.value = label(self.held, None);
            }
        } else if down {
            if let Some(name) = key_name(key) {
                self.set(studio, label(self.held | held_modifiers(), Some(&name)));
            } else {
                self.complete = false;
                self.value = label(self.held, None);
                self.issue = Some("请使用字母、数字、方向键、空格或 F1 至 F11".into());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recorder_formats_chords_and_preserves_the_result_after_release() -> Result<()> {
        let s = Studio::default();
        let mut r = Recorder::new(0)?;
        for key in [VK_RSHIFT, VK_LCONTROL] {
            r.update(&s, key, true);
        }
        assert_eq!(r.value, "Ctrl+Shift");
        assert!(!r.ready());
        r.update(&s, VK_F5, true);
        for key in [VK_RSHIFT, VK_F5, VK_LCONTROL] {
            r.update(&s, key, false);
        }
        assert_eq!(r.value, "Ctrl+Shift+F5");
        assert!(r.ready());
        r.update(&s, VK_LWIN, true);
        r.update(&s, VK_SHIFT, true);
        r.update(&s, VK_LEFT, true);
        assert_eq!(r.value, "Win+Shift+Left");
        assert!(r.ready());
        r.blur();
        assert_eq!(r.value, "Win+Shift+Left");
        r.update(&s, VK_RMENU, true);
        r.blur();
        assert!(r.value.is_empty());
        r.update(&s, VK_F1, true);
        assert!(!r.ready());
        assert!(r.issue.is_some());
        r.reset(&s);
        assert_eq!(r.value, "Ctrl+Alt+B");
        assert!(r.ready());
        Ok(())
    }

    #[test]
    fn capture_and_registration_use_the_same_key_codes() -> Result<()> {
        for code in 0..=255 {
            if let Some(name) = key_name(VIRTUAL_KEY(code)) {
                assert_eq!(parse(&format!("Alt+{name}"))?.1, u32::from(code));
            }
        }
        let mut s = Studio::default();
        s.bindings.insert("cycle".into(), "alt+ctrl+f9".into());
        let mut r = Recorder::new(1)?;
        for key in [VK_MENU, VK_CONTROL, VK_F9] {
            r.update(&s, key, true);
        }
        assert!(!r.ready());
        assert!(r.issue.as_deref().unwrap().contains("下一个桌面方案"));
        r.registered(&s, FIRST + 3);
        assert!(r.issue.as_deref().unwrap().contains("暂停"));
        r.update(&s, VK_F12, true);
        assert!(!r.ready());
        assert!(Recorder::new(ACTIONS.len()).is_err());
        Ok(())
    }
}
