use super::*;
use crate::{config::UpdateSource, update::State};

impl Painter<'_, '_> {
    pub(super) fn updates(&mut self, l: &Layout) {
        let updates = self.m.updates;
        let (w, h) = (540., 463.);
        let (x, y) = ((l.w - w) * 0.5, (l.h - h) * 0.5);
        let (left, right) = (x + 25., x + w - 25.);
        let bounds = [x, y, w, h];
        let saved = self.g.fg;
        self.g.fg = WHITE;
        self.g.fill(bounds, 24., 0x22263e, 0.985);
        self.g.border(bounds, 24., WHITE, 0.26);
        self.hit(bounds, "blank", "");
        self.label([left, y + 16., 105., 34.], "软件更新", 18, 1);
        self.button([right - 25., y + 18., 30., 30.], "dismiss", "", "x");

        let version = env!("CARGO_PKG_VERSION");
        let release = updates.release.as_ref();
        let latest = release.map_or(version, |r| &r.version);
        let size = release.map_or(1, |r| r.size);
        let mb = |n: u64| n as f64 / (1024. * 1024.);
        let (icon, color, title, detail) = match &updates.state {
            State::Idle => (
                "logo",
                WHITE,
                format!("StarDesk {version}"),
                "检查是否有新的正式版".to_owned(),
            ),
            State::Checking => (
                "refresh-cw",
                0xbdbaff,
                "正在检查更新".into(),
                format!("当前版本 {version}"),
            ),
            State::Latest => (
                "circle-check",
                0x8bf2cc,
                "已是最新版本".into(),
                format!("StarDesk {version}"),
            ),
            State::Available => (
                "sparkles",
                0xbdbaff,
                format!("发现新版本 {latest}"),
                format!(
                    "当前版本 {version}    ·    {} {:.1} MB",
                    if release.is_some_and(|r| r.installer()) {
                        "安装包"
                    } else {
                        "便携包"
                    },
                    mb(size)
                ),
            ),
            State::Downloading(n) => (
                "arrow-down",
                0x8bf2cc,
                format!("正在下载 {latest}    {}%", n * 100 / size),
                format!("{:.1} / {:.1} MB", mb(*n), mb(size)),
            ),
            State::Cancelling => (
                "refresh-cw",
                0xbdbaff,
                "正在取消".into(),
                "等待当前网络请求结束".into(),
            ),
            State::Ready(_) => (
                "badge-check",
                0x8bf2cc,
                format!("已下载并校验 {latest}"),
                "安装后将自动重启 StarDesk，保留壁纸和设置".into(),
            ),
            State::Preparing => (
                "refresh-cw",
                0x8bf2cc,
                format!("正在准备安装 {latest}"),
                "完成当前编辑和导入后，StarDesk 将自动重启".into(),
            ),
            State::Error(e) => ("circle-alert", 0xffb5b3, "更新未完成".into(), e.clone()),
        };
        let card = [left, y + 64., w - 50., 92.];
        self.g.fill(card, 16., 0x9597ff, 0.14);
        self.g.border(card, 16., WHITE, 0.11);
        self.g.icon(icon, left + 18., y + 91., 38., color);
        self.label([left + 72., y + 79., w - 134., 29.], &title, 16, 1);
        self.soft([left + 72., y + 110., w - 134., 23.], &detail);
        if let State::Downloading(bytes) = updates.state {
            let track = [left + 72., y + 139., w - 144., 4.];
            self.g.fill(track, 2., WHITE, 0.13);
            let width = track[2] * bytes as f32 / size as f32;
            if width > 0. {
                self.g
                    .fill([track[0], track[1], width, track[3]], 2., color, 1.);
            }
        }

        self.label([left, y + 171., 208., 25.], "自动检查更新", 14, 1);
        self.soft(
            [left, y + 194., 367., 21.],
            "启动后检查，运行期间每天检查一次",
        );
        self.toggle(
            right - 42.,
            y + 181.,
            self.m.cfg.auto_update_check,
            "update",
            "autoCheck",
        );
        self.label([left, y + 230., 208., 25.], "自动安装更新", 14, 1);
        self.soft(
            [left, y + 253., 390., 21.],
            "自动下载并校验正式版，安装后重启 StarDesk",
        );
        self.toggle(
            right - 42.,
            y + 240.,
            self.m.cfg.auto_install_updates,
            "update",
            "autoInstall",
        );
        self.g.fill([left, y + 287., w - 50., 1.], 0., WHITE, 0.12);
        let (root, installed) = &updates.location;
        self.label(
            [left, y + 350., 112., 30.],
            if *installed {
                "安装版目录"
            } else {
                "便携版目录"
            },
            14,
            1,
        );
        let location = [left + 116., y + 348., w - 166., 34.];
        if contains(location, self.u.mouse) {
            self.g.fill(location, 10., WHITE, 0.09);
        }
        self.soft(
            [location[0] + 8., location[1], location[2] - 42., 34.],
            &root.to_string_lossy(),
        );
        self.g.icon("folder", right - 24., y + 355., 19., 0xbdbaff);
        self.hit(location, "update", "location");
        self.g.fill([left, y + 391., w - 50., 1.], 0., WHITE, 0.12);
        self.label([left, y + 305., 120., 30.], "下载线路", 14, 1);
        self.g
            .fill([right - 253., y + 301., 253., 38.], 19., 0x10132a, 0.52);
        let mut pos = right - 250.;
        for (id, text, choice, width) in [
            ("auto", "自动", UpdateSource::Auto, 66.),
            ("mainland", "中国大陆", UpdateSource::Mainland, 96.),
            ("github", "GitHub", UpdateSource::GitHub, 85.),
        ] {
            let rect = [pos, y + 304., width, 32.];
            let selected = self.m.cfg.update_source == choice;
            if selected {
                self.g.fill(rect, 16., 0x8378ec, 1.);
            } else if !updates.busy() && contains(rect, self.u.mouse) {
                self.g.fill(rect, 16., WHITE, 0.11);
            }
            self.label(rect, text, 12, if selected { 3 } else { 2 });
            if !updates.busy() {
                self.hit(rect, "update", id);
            }
            pos += width;
        }

        let route = match updates.route {
            Some(_) if updates.fallback => "已切换到 GitHub 镜像",
            Some(route) => route.label(),
            None if updates.busy() => "正在选择线路…",
            None => match self.m.cfg.update_source {
                UpdateSource::Auto => "根据网络地区自动选择",
                UpdateSource::Mainland => "CNB / GitHub 镜像",
                UpdateSource::GitHub => "GitHub 直连",
            },
        };
        self.soft([left, y + 405., 185., 36.], route);
        let button = [right - 130., y + 404., 130., 37.];
        if updates.busy() {
            if !matches!(updates.state, State::Cancelling) {
                self.pill(button, "update", "cancel", "取消", false);
            }
        } else if matches!(updates.state, State::Ready(_)) {
            self.pill(
                [right - 254., y + 404., 114., 37.],
                "update",
                "reveal",
                "打开文件位置",
                false,
            );
            self.pill(button, "update", "install", "立即安装", true);
        } else if updates.available() {
            self.pill(
                [right - 244., y + 404., 104., 37.],
                "update",
                "download",
                "仅下载",
                false,
            );
            self.pill(button, "update", "downloadInstall", "下载并安装", true);
        } else {
            self.pill(button, "update", "check", "检查更新", true);
        }
        self.g.fg = saved;
    }
}
