use super::*;

// Dispatch real window messages only to the hidden test manager. Never send
// keystrokes to the user's focused application or change global registrations.
fn deliver(d: &mut Desk, vk: VIRTUAL_KEY, message: u32) -> Result<()> {
    let h = d.main.hwnd;
    let mut msg = MSG::default();
    unsafe {
        PostMessageW(Some(h), message, WPARAM(vk.0 as usize), LPARAM(1))?;
        ensure!(PeekMessageW(&mut msg, Some(h), message, message, PM_REMOVE).as_bool());
    }
    ensure!(msg.wParam.0 == vk.0 as usize && d.key(&msg)?);
    Ok(())
}
pub(super) fn chord(d: &mut Desk, keys: &[VIRTUAL_KEY]) -> Result<()> {
    let sys = keys.contains(&VK_MENU);
    for &vk in keys {
        deliver(d, vk, if sys { WM_SYSKEYDOWN } else { WM_KEYDOWN })?;
    }
    for &vk in keys.iter().rev() {
        if !d.panel.reviewing() {
            break;
        }
        deliver(d, vk, if sys { WM_SYSKEYUP } else { WM_KEYUP })?;
    }
    Ok(())
}
fn draw(d: &mut Desk) -> Result<()> {
    d.main.wake();
    d.dirty = true;
    d.render()?;
    ensure!(!unsafe { IsWindowVisible(d.main.hwnd) }.as_bool());
    Ok(())
}
fn capture(d: &mut Desk, path: &str) -> Result<()> {
    d.main.wake();
    snapshot(d, path)?;
    let hits = &d.panel.hits[&(d.main.hwnd.0 as usize)];
    ensure!(hits
        .iter()
        .all(|h| matches!(h.name, "confirm" | "dismiss" | "blank" | "keyDefault")));
    for h in hits
        .iter()
        .filter(|h| matches!(h.name, "confirm" | "keyDefault"))
    {
        let [x, y, w, height] = h.area;
        ensure!(
            w >= 80.
                && height >= 32.
                && x >= 0.
                && y >= 0.
                && x + w <= d.main.width
                && y + height <= d.main.height
        );
        ensure!(d.panel.hit(d.main.hwnd, [x + w / 2., y + height / 2.]).name == h.name);
    }
    Ok(())
}
fn button(d: &mut Desk, id: &str) -> Result<()> {
    draw(d)?;
    click(d, "studio", id)
}
fn confirm(d: &mut Desk, target: &str) -> Result<()> {
    draw(d)?;
    click(d, "confirm", target)
}

#[test]
#[ignore = "in-window confirmations and shortcut capture with a private window and profile"]
fn review_roundtrip() -> Result<()> {
    ensure!(!config::data_dir()?.join("settings.json").exists());
    let _runtime = Runtime::new()?;
    let mut d = Desk::new()?;
    let h = d.main.hwnd;
    let _parent = HiddenParent::new(h);
    d.icons = None;
    d.entries.clear();
    d.walls.retain(|v| v.source != "system");
    d.panel.jump(view::STUDIO);
    d.panel.selection = Some("moon".into());
    d.sync_preview()?;
    println!("In-app review screenshots at {}", d.data.display());
    for name in ["work", "game", "night"] {
        d.studio_action(&format!("template|{name}"))?;
    }
    d.cfg.studio.profiles[0].rule.time = Some(510);
    d.cfg.studio.profiles[1].rule.process = "steam.exe".into();
    d.cfg.studio.profiles[2].rule.time = Some(1320);
    d.cfg.studio.active = Some("工作模式".into());
    d.cfg.note = "保留便签".into();
    d.save()?;
    let start = Instant::now();
    while !["wind", "city", "moon"]
        .iter()
        .all(|id| d.gpu.images.contains_key(*id))
    {
        draw(&mut d)?;
        ensure!(start.elapsed() < Duration::from_secs(6));
        std::thread::sleep(Duration::from_millis(12));
    }
    let saved = d.cfg.studio.clone();
    button(&mut d, "delete|0")?;
    ensure!(d.cfg.studio == saved && !d.can_switch() && d.editor.is_none());
    capture(&mut d, "delete-profile.png")?;
    d.confirm_review("游戏模式")?;
    ensure!(d.cfg.studio == saved && d.panel.reviewing());
    chord(&mut d, &[VK_RETURN])?;
    ensure!(d.panel.modal.is_none() && d.cfg.studio == saved);
    button(&mut d, "delete|0")?;
    draw(&mut d)?;
    for cmd in ["down", "up"] {
        d.handle(h, serde_json::json!({"cmd":cmd,"x":70,"y":250}))?;
    }
    ensure!(d.panel.page == view::STUDIO && d.panel.modal.is_none() && d.cfg.studio == saved);
    button(&mut d, "replace|0")?;
    capture(&mut d, "replace-profile.png")?;
    confirm(&mut d, "工作模式")?;
    ensure!(d.cfg.studio.profiles[0].rule.time == Some(510));
    ensure!(d.cfg.studio.profiles[0].desktop == d.cfg.snapshot());
    button(&mut d, "delete|0")?;
    let before = d.cfg.studio.clone();
    let profile_dir = d.data.clone();
    d.data = profile_dir.join("settings.json");
    ensure!(d.confirm_review("工作模式").is_err() && d.cfg.studio == before);
    d.data = profile_dir;
    ensure!(d.panel.reviewing());
    confirm(&mut d, "工作模式")?;
    ensure!(
        d.cfg.studio.active.is_none()
            && d.cfg.studio.profiles.len() == 2
            && d.cfg.note == "保留便签"
    );
    ensure!(Config::read(&d.data)?.studio == d.cfg.studio);
    let mut restored = d.cfg.clone();
    restored.note = "读取的备份".into();
    d.review_backup(restored.clone(), "StarDesk-桌面备份.json".into());
    capture(&mut d, "restore-backup.png")?;
    chord(&mut d, &[VK_ESCAPE])?;
    ensure!(d.panel.restore.is_none() && !d.data.join("before-restore.json").exists());
    d.review_backup(restored, "backup.json".into());
    confirm(&mut d, "backup.json")?;
    ensure!(Config::import(&d.data.join("before-restore.json"))?.note == "保留便签");
    ensure!(d.cfg.note == "读取的备份" && d.panel.restore.is_none());
    button(&mut d, "tab|4")?;
    d.panel.selection = Some("moon".into());
    d.sync_preview()?;
    button(&mut d, "key|2")?;
    ensure!(d.editor.is_none() && !d.cfg.studio.hotkeys);
    capture(&mut d, "shortcut-listening.png")?;
    ensure!(!d.panel.hits[&(h.0 as usize)]
        .iter()
        .any(|hit| hit.name == "confirm"));
    chord(&mut d, &[VK_TAB])?;
    ensure!(d.panel.dialog_focus == Some(0));
    chord(&mut d, &[VK_TAB])?;
    ensure!(d.panel.dialog_focus == Some(2)); // Disabled Save is skipped.
    deliver(&mut d, VK_CONTROL, WM_KEYDOWN)?;
    ensure!(d.panel.dialog_focus.is_none());
    deliver(&mut d, VK_SHIFT, WM_KEYDOWN)?;
    ensure!(d.panel.recording.as_ref().unwrap().value == "Ctrl+Shift");
    d.handle(h, serde_json::json!({"cmd":"blurKeys"}))?;
    ensure!(d.panel.recording.as_ref().unwrap().value.is_empty());
    chord(&mut d, &[VK_K])?;
    ensure!(!d.panel.recording.as_ref().unwrap().ready());
    chord(&mut d, &[VK_CONTROL, VK_MENU, VK_N])?;
    ensure!(d
        .panel
        .recording
        .as_ref()
        .unwrap()
        .issue
        .as_deref()
        .is_some_and(|s| s.contains("下一张壁纸")));
    capture(&mut d, "shortcut-conflict.png")?;
    d.confirm_review("random")?;
    ensure!(d.panel.reviewing() && d.cfg.studio.bindings.is_empty());
    chord(&mut d, &[VK_CONTROL, VK_SHIFT, VK_F5])?;
    ensure!(d.panel.recording.as_ref().unwrap().ready() && d.cfg.studio.bindings.is_empty());
    capture(&mut d, "shortcut-recorded.png")?;
    chord(&mut d, &[VK_ESCAPE])?;
    ensure!(d.panel.recording.is_none() && d.cfg.studio.bindings.is_empty());
    button(&mut d, "key|2")?;
    chord(&mut d, &[VK_CONTROL, VK_SHIFT, VK_F5])?;
    confirm(&mut d, "random")?;
    ensure!(shortcuts::binding(&Config::read(&d.data)?.studio, 2) == "Ctrl+Shift+F5");
    button(&mut d, "keys")?;
    button(&mut d, "key|2")?;
    ensure!(d.key(&MSG {
        hwnd: h,
        message: WM_HOTKEY,
        wParam: WPARAM((shortcuts::FIRST + 4) as usize),
        ..Default::default()
    })?);
    ensure!(d.panel.recording.as_ref().unwrap().value == "Ctrl+Alt+H");
    ensure!(!d.key(&MSG {
        hwnd: HWND::default(),
        message: WM_KEYDOWN,
        wParam: WPARAM(VK_Q.0 as usize),
        ..Default::default()
    })?);
    ensure!(d.panel.recording.as_ref().unwrap().value == "Ctrl+Alt+H");
    d.handle(
        h,
        serde_json::json!({"cmd":"hotkey","id": shortcuts::FIRST+4}),
    )?;
    ensure!(!d.hidden && !d.panel.recording.as_ref().unwrap().ready());
    chord(&mut d, &[VK_MENU, VK_RIGHT])?;
    ensure!(d.panel.recording.as_ref().unwrap().value == "Alt+Right");
    let profile_dir = d.data.clone();
    d.data = profile_dir.join("settings.json");
    d.confirm_review("random")?;
    d.data = profile_dir;
    ensure!(shortcuts::binding(&d.cfg.studio, 2) == "Ctrl+Shift+F5");
    ensure!(d.panel.recording.as_ref().unwrap().issue.is_some());
    ensure!(shortcuts::binding(&Config::read(&d.data)?.studio, 2) == "Ctrl+Shift+F5");
    draw(&mut d)?;
    click(&mut d, "keyDefault", "")?;
    ensure!(shortcuts::binding(&d.cfg.studio, 2) == "Ctrl+Shift+F5");
    confirm(&mut d, "random")?;
    ensure!(d.cfg.studio.bindings.is_empty());

    // Resetting all bindings is distinct from resetting the current action.
    button(&mut d, "key|2")?;
    chord(&mut d, &[VK_CONTROL, VK_SHIFT, VK_F5])?;
    confirm(&mut d, "random")?;
    button(&mut d, "key|1")?;
    chord(&mut d, &[VK_CONTROL, VK_MENU, VK_R])?;
    confirm(&mut d, "next")?;
    button(&mut d, "key|2")?;
    draw(&mut d)?;
    click(&mut d, "keyDefault", "")?;
    ensure!(d
        .panel
        .recording
        .as_ref()
        .unwrap()
        .issue
        .as_ref()
        .is_some_and(|text| text.contains("下一张壁纸")));
    chord(&mut d, &[VK_ESCAPE])?;
    d.panel.scroll = d.panel.limit;
    d.panel.goal = d.panel.limit;
    button(&mut d, "keyReset")?;
    capture(&mut d, "shortcut-reset.png")?;
    ensure!(d.cfg.studio.bindings.len() == 2);
    chord(&mut d, &[VK_RETURN])?;
    ensure!(d.panel.modal.is_none() && d.cfg.studio.bindings.len() == 2);
    button(&mut d, "keyReset")?;
    confirm(&mut d, "all")?;
    let settings = Config::read(&d.data)?.studio;
    ensure!(settings.bindings.is_empty() && settings.hotkeys && settings == d.cfg.studio);
    button(&mut d, "keyReset")?;
    ensure!(d.panel.modal.is_none());
    d.panel.reset_scroll();
    button(&mut d, "keys")?;
    unsafe {
        SetWindowPos(
            h,
            None,
            0,
            0,
            (880. * native::scale()) as i32,
            (610. * native::scale()) as i32,
            SWP_NOZORDER | SWP_NOMOVE | SWP_NOACTIVATE,
        )?;
    }
    d.panel.selection = Some("wind".into());
    d.sync_preview()?;
    d.preview.as_mut().context("light preview")?.tex.tone[3] = 1.;
    button(&mut d, "key|0")?;
    chord(&mut d, &[VK_LWIN, VK_SHIFT, VK_LEFT])?;
    capture(&mut d, "shortcut-light.png")?;
    d.handle(h, serde_json::json!({"cmd":"close"}))?;
    ensure!(d.panel.recording.is_none());
    button(&mut d, "tab|0")?;
    d.panel.selection = Some("wind".into());
    d.sync_preview()?;
    d.preview.as_mut().context("light preview")?.tex.tone[3] = 1.;
    d.cfg.studio.profiles[0].name = "晨间工作桌面方案".repeat(4);
    ensure!(d.cfg.studio.profiles[0].name.chars().count() == 32);
    button(&mut d, "delete|0")?;
    capture(&mut d, "delete-light.png")?;
    ensure!(d.gpu.fg == gpu::DARK);
    click(&mut d, "dismiss", "")?;
    ensure!(!d.panel.reviewing() && d.cfg.studio.profiles.len() == 2);
    d.cfg.glass = false;
    button(&mut d, "delete|1")?;
    capture(&mut d, "delete-no-glass.png")?;
    chord(&mut d, &[VK_ESCAPE])?;
    ensure!(d.panel.modal.is_none() && !unsafe { IsWindowVisible(h) }.as_bool());
    d.cfg.glass = true;
    d.action(
        h,
        Hit {
            name: "forgetWall",
            id: "wind".into(),
            ..Default::default()
        },
    )?;
    draw(&mut d)?;
    ensure!(d.panel.reviewing());
    chord(&mut d, &[VK_TAB])?;
    chord(&mut d, &[VK_RETURN])?;
    ensure!(d.panel.modal.is_none() && d.walls.iter().any(|wall| wall.id == "wind"));
    d.cfg.groups.push("演示分组".into());
    d.action(
        h,
        Hit {
            name: "deleteGroup",
            id: "演示分组".into(),
            ..Default::default()
        },
    )?;
    confirm(&mut d, "演示分组")?;
    ensure!(!d.cfg.groups.iter().any(|g| g == "演示分组"));
    Ok(())
}
