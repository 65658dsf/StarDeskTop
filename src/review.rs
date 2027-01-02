//! Short, in-window decisions. The underlying page is inert until dismissal.
use super::*;

impl Ui {
    pub fn reviewing(&self) -> bool {
        matches!(
            self.modal,
            Some((
                "deleteProfile"
                    | "replaceProfile"
                    | "restoreBackup"
                    | "shortcut"
                    | "resetKeys"
                    | "deleteGroup"
                    | "forgetWall",
                _
            ))
        )
    }

    pub fn clear_review(&mut self) {
        self.recording = None;
        self.restore = None;
        self.dialog_focus = None;
    }
}

impl Desk {
    pub fn review(&mut self, kind: &'static str, target: String) {
        self.panel.clear_review();
        self.panel.modal = Some((kind, target));
        // Ignore queued clicks on the old page until the modal is drawn.
        self.panel.hits.remove(&(self.main.hwnd.0 as usize));
        self.pressed = None;
        self.panel.toast = None;
        self.panel.goal = self.panel.scroll;
        self.dirty = true;
    }

    pub fn review_backup(&mut self, cfg: Config, name: String) {
        self.review("restoreBackup", name);
        // Restore exactly what was read and validated, even if the file changes.
        self.panel.restore = Some(Box::new(cfg));
    }

    pub fn record_keys(&mut self, index: usize) -> Result<()> {
        self.end_edit()?;
        let recorder = shortcuts::Recorder::new(index)?;
        self.review("shortcut", shortcuts::ACTIONS[index].0.into());
        self.panel.recording = Some(recorder);
        Ok(())
    }

    pub fn reset_recording(&mut self) {
        if let Some(r) = self.panel.recording.as_mut() {
            r.reset(&self.cfg.studio);
            self.panel.dialog_focus = None;
            self.dirty = true;
        }
    }

    pub fn confirm_review(&mut self, target: &str) -> Result<()> {
        let Some((kind, _)) = self.panel.modal.as_ref().filter(|(_, id)| id == target) else {
            return Ok(());
        };
        match *kind {
            "shortcut" => {
                let Some(r) = self.panel.recording.as_ref().filter(|r| r.ready()) else {
                    return Ok(());
                };
                let mut next = self.cfg.clone();
                let index = r.index;
                let (key, _, default) = shortcuts::ACTIONS[r.index];
                if r.value == default {
                    next.studio.bindings.remove(key);
                } else {
                    next.studio.bindings.insert(key.into(), r.value.clone());
                }
                if let Err(err) = self.save_keys(next) {
                    if let Some(r) = &mut self.panel.recording {
                        r.issue = Some(err.to_string());
                    }
                    self.dirty = true;
                    return Ok(());
                }
                self.toast(
                    if index >= shortcuts::CLIPBOARD
                        && !shortcuts::tool_enabled(self.cfg.utilities, index)
                    {
                        "快捷键已保存，在「工具」中开启对应接管后生效"
                    } else if index >= shortcuts::CLIPBOARD || self.cfg.studio.hotkeys {
                        "快捷键已保存"
                    } else {
                        "快捷键已保存，开启「全局快捷键」后生效"
                    },
                    false,
                );
            }
            "resetKeys" => {
                let mut next = self.cfg.clone();
                next.studio.bindings.clear();
                self.save_keys(next)?;
                self.toast("已恢复所有默认快捷键", false);
            }
            "deleteProfile" | "replaceProfile" => {
                // Resolve by unique name again instead of using a stale list index.
                let mut next = self.cfg.clone();
                let Some(index) = next.studio.profiles.iter().position(|p| p.name == target) else {
                    self.dismiss_dialog();
                    bail!("该方案已移除或改名");
                };
                let replace = *kind == "replaceProfile";
                if replace {
                    next.store_profile(target, true)?;
                } else {
                    next.studio.profiles.remove(index);
                    if next.studio.active.as_deref() == Some(target) {
                        next.studio.active = None;
                    }
                }
                next.save(&self.data)?;
                self.cfg = next;
                self.scheduler.rules_changed();
                self.toast(
                    if replace {
                        "已覆盖桌面方案"
                    } else {
                        "已删除方案，当前桌面已保留"
                    },
                    false,
                );
            }
            "restoreBackup" => {
                ensure!(
                    self.importing.is_none()
                        && self.fetching_defaults.is_none()
                        && !self.updates.installing(),
                    "请等待当前操作完成"
                );
                let Some(cfg) = self.panel.restore.as_ref() else {
                    return Ok(());
                };
                self.cfg.export(&self.data.join("before-restore.json"))?;
                self.restore_backup((**cfg).clone())?;
            }
            "deleteGroup" => self.app_action("deleteGroup", "", target)?,
            "forgetWall" => self.forget_wall(target)?,
            _ => return Ok(()),
        }
        self.dismiss_dialog();
        Ok(())
    }

    pub fn review_hotkey(&mut self, id: i32) {
        if let Some(i) = shortcuts::tool_index(id) {
            if !shortcuts::tool_enabled(self.cfg.utilities, i) {
                return;
            }
        } else if !self.cfg.studio.hotkeys || self.panel.studio.key_status.is_some() {
            return;
        }
        if let Some(rec) = self.panel.recording.as_mut() {
            if cfg!(test) || unsafe { GetForegroundWindow() } == self.main.hwnd {
                rec.registered(&self.cfg.studio, id);
                self.panel.dialog_focus = None;
                self.dirty = true;
            }
        }
    }

    pub fn review_key(&mut self, msg: &MSG) -> Result<bool> {
        if !self.panel.reviewing() || msg.hwnd != self.main.hwnd {
            return Ok(false);
        }
        // A hotkey for this window may precede Escape in the same message
        // batch. Consume it here, before the pending decision can be dismissed.
        if msg.message == native::UTILITY_KEY {
            self.system_shortcut(msg.wParam.0)?;
            return Ok(true);
        }
        if msg.message == WM_HOTKEY {
            self.review_hotkey(msg.wParam.0 as i32);
            return Ok(true);
        }
        let down = match msg.message {
            WM_KEYDOWN | WM_SYSKEYDOWN => true,
            WM_KEYUP | WM_SYSKEYUP => false,
            _ => return Ok(false),
        };
        if down && msg.lParam.0 & (1 << 30) != 0 {
            return Ok(true);
        }
        let key = VIRTUAL_KEY(msg.wParam.0 as u16);
        let recording = self.panel.recording.is_some();
        self.dirty = true;
        if down && (key == VK_ESCAPE || (msg.message == WM_SYSKEYDOWN && key == VK_F4)) {
            self.dismiss_dialog();
        } else if down && (key == VK_TAB || (!recording && matches!(key, VK_LEFT | VK_RIGHT))) {
            let reverse =
                key == VK_LEFT || (key == VK_TAB && unsafe { GetKeyState(VK_SHIFT.0 as i32) < 0 });
            let count = if recording { 3 } else { 2 };
            // Focus starts at Cancel. Positive actions always require an explicit choice.
            let step = |i| (i + if reverse { count - 1 } else { 1 }) % count;
            let mut focus = self.panel.dialog_focus.map_or(0, step);
            if focus == 1 && self.panel.recording.as_ref().is_some_and(|r| !r.ready()) {
                focus = step(focus);
            }
            self.panel.dialog_focus = Some(focus);
        } else if down
            && (key == VK_RETURN || (key == VK_SPACE && self.panel.dialog_focus.is_some()))
        {
            match self.panel.dialog_focus {
                Some(1) => {
                    if let Some((_, id)) = self.panel.modal.clone() {
                        if let Err(e) = self.confirm_review(&id) {
                            self.toast(&format!("{e:#}"), true);
                        }
                    }
                }
                Some(2) => self.reset_recording(),
                Some(0) | None if !recording || self.panel.dialog_focus.is_some() => {
                    self.dismiss_dialog()
                }
                _ => {}
            }
        } else if let Some(r) = &mut self.panel.recording {
            if down {
                self.panel.dialog_focus = None;
            }
            r.update(&self.cfg.studio, key, down);
        }
        Ok(true)
    }
}
