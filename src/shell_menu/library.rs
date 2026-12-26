//! A wallpaper card has library commands, never Explorer's file-delete verb.
use super::*;
use crate::{config::MenuStyle, wallpaper::Wall};
use std::path::Path;
use windows::Win32::System::Com::CoTaskMemFree;

pub(super) struct Item {
    pub action: &'static str,
    pub label: &'static str,
    pub glyph: u16,
    pub separator: bool,
}

fn items(wall: &Wall, active: bool, favorite: bool) -> Vec<Item> {
    let mut rows = Vec::with_capacity(5);
    let mut add = |action, label, glyph, separator| {
        rows.push(Item {
            action,
            label,
            glyph,
            separator,
        });
    };
    add("select", "预览壁纸", 0xe890, false);
    if !active {
        if matches!(wall.kind, "scene" | "web") {
            add("apply", "通过扩展打开", 0xe8a7, false);
        } else {
            add("apply", "应用到桌面", 0xe7f4, false);
        }
    }
    if favorite {
        add("favorite", "取消收藏", 0xeb52, true);
    } else {
        add("favorite", "收藏", 0xeb51, true);
    }
    add("reveal", "打开文件所在位置", 0xe8b7, false);
    if wall.source == "import" {
        add("forgetWall", "从壁纸库删除", 0xe74d, true);
    }
    rows
}

// Supplying the item's absolute PIDL and no children selects that file in
// its parent directory. This also avoids command-line parsing of file names.
pub(crate) fn reveal(path: &Path) -> Result<()> {
    ensure!(path.is_file(), "文件已移动或删除");
    let path = std::path::absolute(path)?;
    unsafe {
        let mut pidl = std::ptr::null_mut();
        SHParseDisplayName(&HSTRING::from(path.as_os_str()), None, &mut pidl, 0, None)
            .context("无法解析文件路径")?;
        let result = if cfg!(test) {
            Ok(())
        } else {
            SHOpenFolderAndSelectItems(pidl, None, 0)
        };
        CoTaskMemFree(Some(pidl.cast()));
        result.context("无法打开文件所在位置")
    }
}

pub fn wallpaper(
    main: HWND,
    at: POINT,
    wall: Wall,
    active: bool,
    favorite: bool,
    style: MenuStyle,
) -> Result<Pending> {
    let host = main.0 as usize;
    on_menu_thread(main, move || unsafe {
        let host = HWND(host as _);
        let rows = items(&wall, active, favorite);
        let owner = Owner::at(at)?;
        let mut selected = if compact(style) {
            let pick = flyout::wallpaper(owner.0, host, at, &rows);
            #[cfg(test)]
            ensure!(matches!(pick, Ok(0)), "壁纸快捷菜单未正确显示或取消");
            pick.unwrap_or(flyout::MORE)
        } else {
            flyout::MORE
        };
        if selected == flyout::MORE {
            let menu = Menu(CreatePopupMenu()?);
            for (i, row) in rows.iter().enumerate() {
                if row.separator {
                    AppendMenuW(menu.0, MF_SEPARATOR, 0, None)?;
                }
                AppendMenuW(menu.0, MF_STRING, i + 1, &HSTRING::from(row.label))?;
            }
            selected = owner.track(menu.0, at)?;
        }
        if selected <= 0 || !IsWindow(Some(host)).as_bool() {
            return Ok(Outcome::Dismissed);
        }
        let action = rows
            .get(selected as usize - 1)
            .context("无效的壁纸操作")?
            .action;
        if action == "reveal" {
            reveal(&wall.file)?;
            return Ok(Outcome::Dismissed);
        }
        Ok(Outcome::Wallpaper {
            action,
            id: wall.id,
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn actions_follow_the_target_and_protect_subscriptions() {
        let mut wall = Wall {
            id: "id".into(),
            title: "a".into(),
            kind: "video",
            source: "import",
            file: "video.mp4".into(),
            preview: None,
            project: None,
        };
        let labels = |w: &Wall, active, favorite| {
            items(w, active, favorite)
                .into_iter()
                .map(|item| item.label)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            labels(&wall, false, false),
            [
                "预览壁纸",
                "应用到桌面",
                "收藏",
                "打开文件所在位置",
                "从壁纸库删除"
            ]
        );
        assert_eq!(
            labels(&wall, true, true),
            ["预览壁纸", "取消收藏", "打开文件所在位置", "从壁纸库删除"]
        );
        for source in ["builtin", "workshop", "engine", "system"] {
            wall.source = source;
            assert!(!items(&wall, false, false)
                .iter()
                .any(|item| item.action == "forgetWall"));
        }
        wall.kind = "scene";
        assert!(labels(&wall, false, true).contains(&"通过扩展打开"));
    }

    #[test]
    fn shell_path_handles_unicode_and_spaces() -> Result<()> {
        let _runtime = crate::Runtime::new()?;
        let file = std::env::temp_dir().join(format!("StarDesk 测试, {}.mp4", std::process::id()));
        std::fs::File::create_new(&file)?;
        let result = reveal(&file);
        std::fs::remove_file(&file)?;
        result?;
        ensure!(reveal(&file).is_err());
        Ok(())
    }
}
