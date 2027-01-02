//! In-window confirmations and keyboard recording share the same glass surface.
use super::*;
use crate::shortcuts;

struct Decision {
    title: &'static str,
    icon: &'static str,
    action: &'static str,
    subject: String,
    detail: String,
    cover: Option<String>,
    fallback: &'static str,
    consequence: &'static str,
    destructive: bool,
}

impl Painter<'_, '_> {
    fn decision(&self, kind: &str, id: &str) -> Decision {
        let cfg = self.m.cfg;
        match kind {
            "deleteProfile" | "replaceProfile" => {
                let replace = kind == "replaceProfile";
                let profile = cfg.studio.profiles.iter().find(|p| p.name == id);
                let cover = profile.and_then(|p| p.desktop.wallpaper.clone());
                let wallpaper = cover.as_ref().map_or("系统桌面", |key| {
                    self.m.walls.iter().find(|w| &w.id == key).map_or("文件不可用", |w| w.title.as_str())
                });
                let count = profile.map_or(0, |p| p.desktop.layout.widgets.len());
                Decision {
                    title: if replace { "覆盖桌面方案？" } else { "删除桌面方案？" },
                    icon: if replace { "copy" } else { "trash-2" },
                    action: if replace { "覆盖方案" } else { "删除方案" },
                    subject: id.to_owned(),
                    detail: format!("{count} 个组件与分组  ·  {wallpaper}"),
                    cover,
                    fallback: "panels-top-left",
                    consequence: if replace {
                        "将当前桌面保存到这套方案，保留原有的自动切换规则。"
                    } else if profile.is_some_and(|p| p.rule.time.is_some() || !p.rule.process.is_empty()) {
                        "同时删除这套方案的切换规则。当前桌面和文件都会保留。"
                    } else {
                        "只删除这套方案，当前桌面、便签和壁纸文件都会保留。"
                    },
                    destructive: !replace,
                }
            }
            "resetKeys" => Decision {
                title: "重置所有快捷键？",
                icon: "rotate-ccw",
                action: "全部重置",
                subject: "桌面与工具快捷键".into(),
                detail: format!(
                    "{} 项自定义按键  ·  共 {} 项操作",
                    cfg.studio.bindings.len(),
                    shortcuts::ACTIONS.len()
                ),
                cover: None,
                fallback: "keyboard",
                consequence: "所有按键将恢复为默认组合，各项开关保持不变。",
                destructive: true,
            },
            "restoreBackup" => Decision {
                title: "恢复配置备份？",
                icon: "rotate-ccw",
                action: "恢复备份",
                subject: id.into(),
                detail: self.u.restore.as_ref().map(|c| {
                    format!(
                        "{} 个方案  ·  {} 个组件与分组  ·  {} 张收藏",
                        c.studio.profiles.len(),
                        c.widgets.len(),
                        c.favorites.len()
                    )
                }).unwrap_or_default(),
                cover: None,
                fallback: "file",
                consequence: "恢复将覆盖设置、分组和便签，原配置会自动备份。\n备份包含本地路径，请只恢复可信文件。",
                destructive: false,
            },
            "deleteGroup" => Decision {
                title: "删除图标分组？",
                icon: "trash-2",
                action: "删除分组",
                subject: cfg.group_label(id).into(),
                detail: format!("{} 个图标", self.m.entries.iter().filter(|entry| entry.group == id).count()),
                cover: None,
                fallback: "folder",
                consequence: "组内图标将恢复自动分类，原来的文件和快捷方式都会保留。",
                destructive: true,
            },
            _ => Decision {
                title: "从壁纸库删除？",
                icon: "trash-2",
                action: "删除壁纸",
                subject: self.m.walls.iter().find(|w| w.id == id).map_or(id, |w| w.title.as_str()).into(),
                detail: if self.m.active == Some(id) { "正在使用" } else { "壁纸库" }.into(),
                cover: Some(id.into()),
                fallback: "image",
                consequence: if self.m.active == Some(id) {
                    "将停止播放并从壁纸库和收藏中移除，磁盘上的文件会保留。"
                } else {
                    "将从壁纸库和收藏中移除，磁盘上的文件会保留。"
                },
                destructive: true,
            },
        }
    }

    pub(super) fn review_dialog(
        &mut self,
        l: &Layout,
        s: &Screen,
        tex: &Texture,
        kind: &str,
        id: &str,
    ) -> Result<()> {
        let decision = (kind != "shortcut").then(|| self.decision(kind, id));
        let recording = decision.is_none();
        let (icon, title, action) = decision
            .as_ref()
            .map_or(("keyboard", "录制快捷键", "保存"), |d| {
                (d.icon, d.title, d.action)
            });
        let danger = decision.as_ref().is_some_and(|d| d.destructive);
        let enabled = !recording || self.u.recording.as_ref().is_some_and(|r| r.ready());
        let w = (if recording { 488_f32 } else { 464_f32 }).min(l.w - 32.);
        // Long profile names must stay distinguishable before a destructive action.
        let expanded =
            matches!(kind, "replaceProfile" | "deleteProfile") && id.chars().count() > 17;
        let extra = if expanded { 25. } else { 0. };
        let h = extra
            + if recording {
                282.
            } else if kind == "restoreBackup" || w < 440. {
                285.
            } else {
                260.
            };
        let x = ((l.w - w) * 0.5).round();
        let y = ((l.h - h) * 0.5).round();
        let r = [x, y, w, h];
        let screen = [0., 0., l.w, l.h];
        self.hits.clear();
        self.hit(screen, "dismiss", "");
        self.hit(r, "blank", "");
        let old = self.g.fg;
        let light = old == DARK && self.m.cfg.glass;
        let fg = if light { DARK } else { WHITE };
        self.g.fg = fg;
        self.g.fill(screen, 0., 0x060b1b, 0.57);
        for i in 1..=10 {
            let a = i as f32 * 1.65;
            self.g.fill(
                inset([x, y + 6., w, h], -a),
                24. + a,
                0x02071b,
                0.045 - i as f32 * 0.004,
            );
        }
        if self.m.cfg.glass {
            self.g.dialog_glass(s, tex, r)?;
            self.g.fill(
                r,
                24.,
                if light { 0xf4f6ff } else { 0x151a30 },
                if light { 0.73 } else { 0.61 },
            );
        } else {
            self.g.fill(r, 24., 0x24273e, 1.);
        }
        self.g
            .border(r, 24., WHITE, if light { 0.68 } else { 0.34 });
        let accent = match (danger, light) {
            (true, true) => 0xa52143,
            (true, false) => 0xffadbb,
            (false, true) => 0x483891,
            (false, false) => 0xc5c1ff,
        };
        self.g.fill([x + 24., y + 20., 36., 36.], 13., accent, 0.14);
        self.g.icon(icon, x + 32., y + 28., 20., accent);
        self.label([x + 72., y + 17., w - 134., 41.], title, 19, 1);
        self.button([x + w - 54., y + 21., 32., 32.], "dismiss", "", "x");
        if let Some(d) = &decision {
            let card = [x + 24., y + 73., w - 48., 72. + extra];
            self.g.fill(card, 16., fg, 0.075);
            self.g.border(card, 16., fg, 0.12);
            let preview = [x + 34., y + 83. + extra * 0.5, 88., 52.];
            let loaded = d
                .cover
                .as_ref()
                .is_some_and(|key| self.g.image(key, preview, 10.));
            let left = if loaded {
                self.g.border(preview, 10., WHITE, 0.24);
                x + 136.
            } else {
                self.g
                    .fill([x + 35., y + 84. + extra * 0.5, 50., 50.], 12., fg, 0.085);
                self.g
                    .icon(d.fallback, x + 48., y + 97. + extra * 0.5, 24., fg);
                x + 99.
            };
            let space = x + w - 38. - left;
            self.label(
                [left, y + 83., space, 27. + extra],
                &d.subject,
                if expanded { 15 } else { 16 },
                if expanded { 5 } else { 1 },
            );
            self.soft([left, y + 111. + extra, space, 22.], &d.detail);
            self.g.text(
                [x + 25., y + 159. + extra, w - 50., h - 222. - extra],
                d.consequence,
                13,
                4,
                fg,
                0.87,
            );
        } else {
            self.recorder(r, accent, light);
        }
        let bottom = y + h - 61.;
        let cancel = [x + w - 233., bottom, 92., 38.];
        let confirm = [x + w - 130., bottom, 106., 38.];
        self.pill(cancel, "dismiss", "", "取消", false);
        if danger {
            let hover = contains(confirm, self.u.mouse);
            self.g.fill(
                confirm,
                19.,
                if light { 0xba274c } else { 0xffaabc },
                if hover { 1. } else { 0.94 },
            );
            self.g.text(
                confirm,
                action,
                13,
                3,
                if light { WHITE } else { 0x3a1021 },
                1.,
            );
            self.hit(confirm, "confirm", id);
        } else if enabled {
            self.pill(confirm, "confirm", id, action, true);
        } else {
            self.g.fill(confirm, 19., fg, 0.13);
            self.g.text(confirm, action, 13, 3, fg, 0.52);
        }
        let reset = [x + 24., bottom, 108., 38.];
        if recording {
            self.pill(reset, "keyDefault", "", "恢复默认", false);
        }
        if let Some(focus) = self.u.dialog_focus {
            let area = match focus {
                1 => confirm,
                2 => reset,
                _ => cancel,
            };
            self.g.border(inset(area, -3.), 22., fg, 0.8);
        }
        self.g.fg = old;
        Ok(())
    }

    fn recorder(&mut self, [x, y, w, _]: Rect, accent: u32, light: bool) {
        let Some(rec) = self.u.recording.as_ref() else {
            return;
        };
        let fg = self.g.fg;
        let current = shortcuts::binding(&self.m.cfg.studio, rec.index).replace('+', " + ");
        self.g.text(
            [x + 26., y + 64., w * 0.48, 26.],
            shortcuts::ACTIONS[rec.index].1,
            14,
            1,
            fg,
            1.,
        );
        self.g.text(
            [x + w * 0.48, y + 64., w * 0.52 - 26., 26.],
            &format!("当前  {current}"),
            12,
            8,
            fg,
            0.76,
        );
        let field = [x + 24., y + 99., w - 48., 74.];
        let edge = if rec.issue.is_some() {
            if light {
                0xa52143
            } else {
                0xffaabc
            }
        } else {
            accent
        };
        self.g.fill(field, 16., fg, 0.07);
        self.g.border(field, 16., edge, 0.65);
        if rec.value.is_empty() {
            self.g.text(field, "请直接按下组合键", 16, 3, fg, 0.93);
        } else {
            let parts = rec.value.split('+').map(str::trim).collect::<Vec<_>>();
            let width = |part: &str| (part.len() as f32 * 8. + 24.).max(38.);
            let total =
                parts.iter().map(|p| width(p)).sum::<f32>() + 22. * (parts.len() - 1) as f32;
            let mut left = x + (w - total) * 0.5;
            for (i, part) in parts.iter().enumerate() {
                if i > 0 {
                    self.g
                        .text([left, y + 117., 22., 38.], "+", 15, 2, fg, 0.62);
                    left += 22.;
                }
                let cap = [left, y + 116., width(part), 37.];
                self.g.fill([left, y + 119., cap[2], 37.], 9., fg, 0.19);
                self.g
                    .fill(cap, 9., if light { 0xffffff } else { 0x42475f }, 1.);
                self.g.border(cap, 9., fg, 0.3);
                let arrow = match *part {
                    "Left" => Some("arrow-left"),
                    "Right" => Some("arrow-right"),
                    "Up" => Some("arrow-up"),
                    "Down" => Some("arrow-down"),
                    _ => None,
                };
                if let Some(icon) = arrow {
                    self.g
                        .icon(icon, left + (cap[2] - 19.) * 0.5, cap[1] + 9., 19., fg);
                } else {
                    self.g.text(
                        cap,
                        if *part == "Space" { "空格" } else { part },
                        15,
                        3,
                        fg,
                        1.,
                    );
                }
                left += cap[2];
            }
        }
        let hint = rec.issue.as_deref().unwrap_or(if rec.ready() {
            if rec.index >= shortcuts::CLIPBOARD
                && !shortcuts::tool_enabled(self.m.cfg.utilities, rec.index)
            {
                "保存后，在「工具」中开启对应的接管开关即可使用。"
            } else if rec.index >= shortcuts::CLIPBOARD || self.m.cfg.studio.hotkeys {
                "可重新按键替换，点击「保存」后生效。"
            } else {
                "可重新按键替换。保存后请开启「全局快捷键」。"
            }
        } else {
            "按住 Ctrl、Alt 或 Win，再按另一个键。Esc 取消。"
        });
        self.g.text(
            [x + 25., y + 181., w - 50., 29.],
            hint,
            12,
            2,
            if rec.issue.is_some() { edge } else { fg },
            0.89,
        );
    }
}
