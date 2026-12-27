//! Per-user Windows accent. Write once per applied wallpaper, using a small
//! mip of its own texture. Never sample the screen or change application mode.
use crate::{
    gpu::{Gpu, Pixels},
    media::Background,
};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
};
use windows::{
    core::{w, HSTRING},
    Win32::{
        Foundation::*, Storage::FileSystem::*, System::Registry::*, UI::WindowsAndMessaging::*,
    },
};

type Rgb = [u8; 3];
fn dominant(p: &Pixels) -> Option<Rgb> {
    // Prefer a populated hue over a flat average of complementary colors.
    // Shadows, highlights and nearly neutral pixels get less weight.
    let mut bins = [[0f32; 4]; 24];
    let mut mean = [0f32; 3];
    let mut n = 0.;
    for &[b, g, r, a] in p.bytes.as_chunks::<4>().0 {
        if a < 180 {
            continue;
        }
        let rgb = [r, g, b].map(|c| c as f32);
        let [r, g, b] = rgb;
        let max = r.max(g).max(b);
        let min = r.min(g).min(b);
        let spread = max - min;
        for i in 0..3 {
            mean[i] += rgb[i];
        }
        n += 1.;
        if spread < 16. || max < 42. {
            continue;
        }
        let hue = if max == r {
            (g - b) / spread
        } else if max == g {
            2. + (b - r) / spread
        } else {
            4. + (r - g) / spread
        };
        let bin = &mut bins[(hue.rem_euclid(6.) * 4.).round() as usize % 24];
        let weight = spread.sqrt() * (1. - ((max + min) / 255. - 1.).abs() * 0.65);
        for i in 0..3 {
            bin[i] += rgb[i] * weight;
        }
        bin[3] += weight;
    }
    if n == 0. {
        return None;
    }
    let best = bins.iter().max_by(|a, b| a[3].total_cmp(&b[3]))?;
    let rgb = if best[3] > n * 0.17 {
        [best[0] / best[3], best[1] / best[3], best[2] / best[3]]
    } else {
        mean.map(|c| c / n)
    };
    // Keep the main accent legible on both light and dark surfaces.
    let luma = rgb[0] * 0.2126 + rgb[1] * 0.7152 + rgb[2] * 0.0722;
    let shift = luma.clamp(86., 152.) - luma;
    Some(rgb.map(|c| (c + shift).round().clamp(0., 255.) as u8))
}

const EXPLORER: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\Accent";
const DWM: &str = r"Software\Microsoft\Windows\DWM";
const THEME: &str = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";
const KEYS: [(&str, &str); 8] = [
    (r"Control Panel\Desktop", "AutoColorization"),
    (EXPLORER, "AccentPalette"),
    (EXPLORER, "AccentColorMenu"),
    (EXPLORER, "StartColorMenu"),
    (DWM, "AccentColor"),
    (DWM, "ColorizationColor"),
    (DWM, "ColorizationAfterglow"),
    (THEME, "ColorPrevalence"),
];
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
enum Data {
    #[default]
    Absent,
    Number(u32),
    Palette([u8; 32]),
}
type Values = [Data; KEYS.len()];
fn path(i: usize) -> HSTRING {
    if cfg!(test) {
        return HSTRING::from(format!(
            r"Software\StarDesk-AccentTest-{}",
            std::process::id()
        ));
    }
    HSTRING::from(KEYS[i].0)
}
fn read() -> Result<Values> {
    let mut values = Values::default();
    for (i, (_, key)) in KEYS.iter().enumerate() {
        let mut raw = [0u8; 32];
        let mut n = 32;
        let mut kind = REG_VALUE_TYPE::default();
        let result = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                &path(i),
                &HSTRING::from(*key),
                RRF_RT_ANY,
                Some(&mut kind),
                Some(raw.as_mut_ptr().cast()),
                Some(&mut n),
            )
        };
        if result == ERROR_FILE_NOT_FOUND || result == ERROR_PATH_NOT_FOUND {
            continue;
        }
        result.ok().context("无法读取 Windows 主题色")?;
        values[i] = match (kind, n) {
            (REG_DWORD, 4) if i != 1 => {
                Data::Number(u32::from_le_bytes(raw[..4].try_into().unwrap()))
            }
            (REG_BINARY, 32) if i == 1 => Data::Palette(raw),
            _ => anyhow::bail!("Windows 的 {key} 格式不受支持，已保留原配色"),
        };
    }
    Ok(values)
}
fn write(i: usize, v: Data) -> Result<()> {
    let key = HSTRING::from(KEYS[i].1);
    let path = path(i);
    unsafe {
        let status = match v {
            Data::Absent => RegDeleteKeyValueW(HKEY_CURRENT_USER, &path, &key),
            Data::Number(value) if i != 1 => RegSetKeyValueW(
                HKEY_CURRENT_USER,
                &path,
                &key,
                REG_DWORD.0,
                Some(value.to_le_bytes().as_ptr().cast()),
                4,
            ),
            Data::Palette(bytes) if i == 1 => RegSetKeyValueW(
                HKEY_CURRENT_USER,
                &path,
                &key,
                REG_BINARY.0,
                Some(bytes.as_ptr().cast()),
                32,
            ),
            _ => anyhow::bail!("主题色备份格式错误"),
        };
        if status == ERROR_FILE_NOT_FOUND && v == Data::Absent {
            return Ok(());
        }
        status.ok().context("无法写入 Windows 主题色")?;
    }
    Ok(())
}
fn scheme(rgb: Rgb, base: Values) -> Values {
    let mut values = base;
    let mut palette = if let Data::Palette(p) = base[1] {
        p
    } else {
        [0; 32]
    };
    for (i, t) in [0.72, 0.5, 0.23, 0., -0.23, -0.43, -0.66]
        .into_iter()
        .enumerate()
    {
        for (c, v) in rgb.iter().enumerate() {
            let v = f32::from(*v);
            palette[i * 4 + c] = (v + if t > 0. { (255. - v) * t } else { v * t }).round() as u8;
        }
    }
    let [r, g, b] = rgb;
    let menu = Data::Number(u32::from_le_bytes([r, g, b, 255]));
    let alpha = if let Data::Number(v) = base[5] {
        v.to_be_bytes()[0]
    } else {
        0xc4
    };
    if matches!(base[0], Data::Number(_)) {
        values[0] = Data::Number(0);
    }
    values[1] = Data::Palette(palette);
    values[2] = menu;
    values[3] = Data::Number(u32::from_le_bytes([
        palette[16],
        palette[17],
        palette[18],
        255,
    ]));
    values[4] = menu;
    values[5] = Data::Number(u32::from_be_bytes([alpha, r, g, b]));
    values[6] = values[5];
    values[7] = Data::Number(1);
    values
}
fn notify(values: Values) {
    if cfg!(test) {
        return;
    }
    unsafe {
        if let Data::Number(color) = values[5] {
            let _ = PostMessageW(
                Some(HWND_BROADCAST),
                WM_DWMCOLORIZATIONCOLORCHANGED,
                WPARAM(color as usize),
                LPARAM(0),
            );
        }
        let _ = SendMessageTimeoutW(
            HWND_BROADCAST,
            WM_SETTINGCHANGE,
            WPARAM(0),
            LPARAM(w!("ImmersiveColorSet").as_ptr() as isize),
            SMTO_ABORTIFHUNG | SMTO_BLOCK,
            100,
            None,
        );
    }
}
#[derive(Serialize, Deserialize)]
struct Snapshot {
    before: Values,
    applied: Values,
    previous: Values,
}
pub struct Accent {
    marker: PathBuf,
    id: Option<String>,
    pub color: Option<u32>,
    saved: Option<Snapshot>,
    notifications: Option<(std::sync::mpsc::Sender<Values>, std::thread::JoinHandle<()>)>,
}
impl Accent {
    pub fn new(data: &Path) -> Self {
        Self {
            marker: data.join("accent.restore.json"),
            id: None,
            color: None,
            saved: None,
            notifications: None,
        }
    }
    fn publish(&mut self, values: Values) {
        if cfg!(test) {
            return;
        }
        // A broadcast can wait for every open application. Keep it off the
        // render thread and collapse superseded palette notifications.
        if self.notifications.is_none() {
            let (tx, rx) = std::sync::mpsc::channel();
            if let Ok(worker) = std::thread::Builder::new()
                .name("Windows colors".into())
                .spawn(move || {
                    while let Ok(values) = rx.recv() {
                        notify(rx.try_iter().last().unwrap_or(values));
                    }
                })
            {
                self.notifications = Some((tx, worker));
            }
        }
        if self
            .notifications
            .as_ref()
            .is_none_or(|(tx, _)| tx.send(values).is_err())
        {
            notify(values);
        }
    }
    pub fn restore(&mut self) -> Result<()> {
        self.id = None;
        self.color = None;
        if self.saved.is_none() && self.marker.try_exists()? {
            self.saved = Some(serde_json::from_slice(&fs::read(&self.marker)?)?);
        }
        let Some(saved) = &self.saved else {
            return Ok(());
        };
        let mut current = read()?;
        let mut changed = false;
        for (i, v) in current.iter_mut().enumerate() {
            // Respect manual changes the user made outside StarDesk.
            if (*v == saved.applied[i] || *v == saved.previous[i]) && *v != saved.before[i] {
                write(i, saved.before[i])?;
                *v = saved.before[i];
                changed = true;
            }
        }
        if changed {
            self.publish(current);
        }
        fs::remove_file(&self.marker)?;
        self.saved = None;
        Ok(())
    }
    fn apply(&mut self, rgb: Rgb) -> Result<()> {
        let current = read()?;
        let mut before = current;
        if let Some(prev) = &self.saved {
            for (i, v) in before.iter_mut().enumerate() {
                if *v == prev.applied[i] {
                    *v = prev.before[i];
                }
            }
        }
        let applied = scheme(rgb, current);
        let state = Snapshot {
            before,
            applied,
            previous: current,
        };
        let tmp = self.marker.with_extension("next");
        fs::write(&tmp, serde_json::to_vec(&state)?)?;
        unsafe {
            MoveFileExW(
                &HSTRING::from(tmp.as_os_str()),
                &HSTRING::from(self.marker.as_os_str()),
                MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
            )?;
        }
        self.saved = Some(state);
        for (i, v) in applied.iter().enumerate() {
            if current[i] != *v {
                write(i, *v)?;
            }
        }
        if current != applied {
            self.publish(applied);
        }
        self.color = Some(u32::from_be_bytes([0, rgb[0], rgb[1], rgb[2]]));
        Ok(())
    }
    pub fn sync(&mut self, id: Option<&str>, bg: &Background, gpu: &Gpu) -> Result<()> {
        if id == self.id.as_deref() {
            return Ok(());
        }
        let Some(id) = id else { return self.restore() };
        if bg.id != id || bg.tex.w <= 1 {
            return Ok(());
        }
        let mip = bg.tex.w.max(bg.tex.h).ilog2().saturating_sub(5);
        let p = gpu.readback(&bg.tex.tex, mip)?;
        if let Some(color) = dominant(&p) {
            self.apply(color)?;
            self.id = Some(id.to_owned());
        }
        Ok(())
    }
    pub fn begin_shutdown(&mut self) {
        if self.saved.is_some() {
            let _ = self.restore();
        }
    }
}
impl Drop for Accent {
    fn drop(&mut self) {
        self.begin_shutdown();
        if let Some((tx, worker)) = self.notifications.take() {
            drop(tx);
            let _ = worker.join();
        }
    }
}

#[cfg(test)]
pub fn cleanup_test_key() -> Result<()> {
    anyhow::ensure!(read()? == Values::default(), "测试配色未还原");
    unsafe {
        RegDeleteKeyW(HKEY_CURRENT_USER, &path(0)).ok()?;
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "uses two hidden windows and a private notification, never broadcasts"]
    fn shutdown_unhooks_windows_before_waiting() -> Result<()> {
        use std::{sync::mpsc, time::Instant};
        let _runtime = crate::Runtime::new()?;
        let mut desk = crate::Desk::new()?;
        let widget = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW,
                w!("STATIC"),
                None,
                WS_POPUP,
                0,
                0,
                240,
                160,
                None,
                None,
                None,
                None,
            )?
        };
        desk.widgets
            .insert("test".into(), crate::Screen::new(&desk.gpu, widget)?);
        let ids = [desk.main.hwnd.0 as usize, widget.0 as usize];
        let (tx, rx) = mpsc::channel();
        let (report, result) = mpsc::channel();
        desk.accent.notifications = Some((
            tx,
            std::thread::spawn(move || {
                while rx.recv().is_ok() {}
                let now = Instant::now();
                let alive = ids.map(|id| unsafe {
                    let window = HWND(id as _);
                    if !IsWindow(Some(window)).as_bool() {
                        return false;
                    }
                    let _ = SendMessageTimeoutW(
                        window,
                        WM_NULL,
                        WPARAM(0),
                        LPARAM(0),
                        SMTO_ABORTIFHUNG | SMTO_BLOCK,
                        100,
                        None,
                    );
                    true
                });
                report.send((alive, now.elapsed())).unwrap();
            }),
        ));
        let start = Instant::now();
        drop(desk);
        let (alive, wait) = result.recv()?;
        println!(
            "windows still attached {alive:?}, notification wait {wait:?}, shutdown {:?}",
            start.elapsed()
        );
        assert_eq!(alive, [false; 2]);
        Ok(())
    }
    #[test]
    fn palette_encoding_and_low_contrast() {
        let result = scheme([0x30, 0x72, 0xab], Values::default());
        assert_eq!(result[2], Data::Number(0xffab7230));
        assert_eq!(result[5], Data::Number(0xc43072ab));
        let Data::Palette(p) = result[1] else {
            panic!()
        };
        assert_eq!(&p[12..15], &[0x30, 0x72, 0xab]);
        assert!(p[0] > p[12] && p[12] > p[24]);
        let pixels = Pixels {
            w: 3,
            h: 1,
            bytes: vec![255, 255, 255, 255, 0, 0, 0, 255, 0, 0, 200, 255],
        };
        let [r, g, b] = dominant(&pixels).unwrap();
        assert!(r > g && r > b);
    }
    #[test]
    fn restore_previous_color_and_preserve_external_edits() -> Result<()> {
        let data = crate::config::data_dir()?.join("accent-test");
        fs::create_dir_all(&data)?;
        write(2, Data::Number(0xff445566))?;
        write(7, Data::Number(0))?;
        let original = read()?;
        let mut control = Accent::new(&data);
        control.apply([68, 100, 215])?;
        control.apply([190, 86, 81])?;
        write(2, Data::Number(0xff773322))?;
        let mut after = original;
        after[2] = Data::Number(0xff773322);
        control.saved = None;
        Accent::new(&data).restore()?;
        assert_eq!(read()?, after);
        write(2, Data::Absent)?;
        write(7, Data::Absent)?;
        cleanup_test_key()
    }
}
