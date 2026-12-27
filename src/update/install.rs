//! The running instance stays alive until a temporary copy has authenticated
//! and staged the replacement. The helper waits on that exact process handle.
use super::*;
use std::{
    ffi::OsString,
    io::{self, Seek},
    os::windows::{ffi::OsStringExt, fs::OpenOptionsExt},
    process::{Child, Command, Stdio},
};
use windows::{
    core::PWSTR,
    Win32::{
        Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0},
        System::Threading::*,
    },
};

const MAIN: &str = "StarDesk.exe";
const ENGINE: &str = "StarDeskEngine.exe";
const HELPER: &str = "StarDeskUpdate.exe";
const SETUP: &str = "setup.exe";
const PREFIX: &str = ".StarDesk-update-";
pub const APPLY: &str = "--apply-update";
pub const UPDATED: &str = "--updated";
pub const FAILED: &str = "--update-failed";

pub(super) fn installed(root: &Path) -> bool {
    root.join("unins000.dat").is_file() && root.join("unins000.exe").is_file()
}

fn valid_stage(name: &str) -> bool {
    name.strip_prefix(PREFIX)
        .is_some_and(|s| s.len() == 32 && s.bytes().all(|c| c.is_ascii_hexdigit()))
}

// Remove only our own temporary files, never recurse or delete rollback copies.
fn clean(stage: &Path) {
    if !stage
        .file_name()
        .and_then(|s| s.to_str())
        .is_some_and(valid_stage)
        || !stage
            .symlink_metadata()
            .is_ok_and(|m| m.is_dir() && !m.file_type().is_symlink())
    {
        return;
    }
    for file in [MAIN, ENGINE, SETUP, HELPER] {
        let _ = fs::remove_file(stage.join(file));
    }
    let _ = fs::remove_dir(stage);
}

fn schedule_cleanup(stage: PathBuf) {
    std::thread::spawn(move || {
        for _ in 0..50 {
            clean(&stage);
            if !stage.join(HELPER).exists() {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    });
}

pub fn cleanup(name: &str) {
    if !valid_stage(name) {
        return;
    }
    if let Ok(path) = std::env::current_exe() {
        let stage = path.with_file_name(name);
        schedule_cleanup(stage);
    }
}

pub(super) struct Pending {
    child: Child,
    stage: PathBuf,
    committed: bool,
}
impl Drop for Pending {
    fn drop(&mut self) {
        if !self.committed {
            drop(self.child.stdin.take());
            schedule_cleanup(self.stage.clone());
        }
    }
}

impl Pending {
    pub(super) fn prepare(release: &Release) -> Result<Self> {
        let exe = std::env::current_exe()?;
        let root = exe.parent().context("无法定位程序目录")?;
        release.authorize()?;
        ensure!(
            exe.file_name()
                .is_some_and(|s| s.eq_ignore_ascii_case(MAIN)),
            "请将主程序文件名恢复为 StarDesk.exe"
        );
        let id = windows::core::GUID::new()?.to_u128();
        let stage = root.join(format!("{PREFIX}{id:032x}"));
        fs::create_dir(&stage).context("程序目录不可写，请检查文件夹权限")?;
        let helper = stage.join(HELPER);
        let spawn = || -> Result<Child> {
            fs::copy(&exe, &helper)?;
            Ok(Command::new(&helper)
                .arg(APPLY)
                .arg(std::process::id().to_string())
                .arg(serde_json::to_string(release)?)
                .current_dir(&stage)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()?)
        };
        let child = spawn()
            .inspect_err(|_| clean(&stage))
            .context("无法启动更新程序")?;
        let mut pending = Self {
            child,
            stage,
            committed: false,
        };
        let mut ready = [0];
        pending
            .child
            .stdout
            .as_mut()
            .unwrap()
            .read_exact(&mut ready)
            .context("更新程序未响应")?;
        ensure!(ready == [1], "更新包校验或解压失败，请检查空间并重新下载");
        Ok(pending)
    }
    pub(super) fn commit(mut self, hidden: bool) -> Result<()> {
        self.child
            .stdin
            .take()
            .unwrap()
            .write_all(&[if hidden { 2 } else { 1 }])
            .context("更新程序已停止，请重试")?;
        self.committed = true;
        Ok(())
    }
}

struct Parent(HANDLE);
impl Drop for Parent {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}
impl Parent {
    fn open(pid: u32, root: &Path) -> Result<Self> {
        let process = Self(unsafe {
            OpenProcess(
                PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
                false,
                pid,
            )?
        });
        let mut path = vec![0u16; 32768];
        let mut n = path.len() as u32;
        unsafe {
            QueryFullProcessImageNameW(
                process.0,
                PROCESS_NAME_WIN32,
                PWSTR(path.as_mut_ptr()),
                &mut n,
            )?;
        }
        let exe = PathBuf::from(OsString::from_wide(&path[..n as usize]));
        ensure!(
            exe.canonicalize()? == root.join(MAIN).canonicalize()?,
            "主程序目录不匹配"
        );
        Ok(process)
    }
    fn wait(&self) -> Result<()> {
        ensure!(
            unsafe { WaitForSingleObject(self.0, 60_000) } == WAIT_OBJECT_0,
            "等待 StarDesk 退出超时"
        );
        Ok(())
    }
}

fn locked(path: &Path) -> Result<File> {
    Ok(File::options().read(true).share_mode(1).open(path)?)
}
fn verify(mut file: File, release: &Release) -> Result<File> {
    ensure!(file.metadata()?.len() == release.size, "更新包大小不匹配");
    let hash = net::sha256()?;
    let mut buf = vec![0; 64 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n])?;
    }
    ensure!(
        hash.finish()?.eq_ignore_ascii_case(&release.sha256),
        "更新包已更改"
    );
    file.rewind()?;
    Ok(file)
}

fn unpack(file: File, stage: &Path) -> Result<Vec<File>> {
    let mut archive = zip::ZipArchive::new(file)?;
    let mut locks = Vec::new();
    // Exact root entries only. No archive-controlled path is written to disk.
    for name in [MAIN, ENGINE] {
        let entry = archive.by_name(name)?;
        let length = entry.size();
        ensure!(
            entry.is_file() && !entry.is_symlink() && (1..=64 * 1024 * 1024).contains(&length),
            "程序文件无效"
        );
        let target = stage.join(name);
        let mut out = File::create_new(&target)?;
        ensure!(
            io::copy(&mut entry.take(length + 1), &mut out)? == length,
            "程序文件不完整"
        );
        out.sync_all()?;
        drop(out);
        // Allow renaming, but prevent additional writers.
        locks.push(File::options().read(true).share_mode(1 | 4).open(target)?);
    }
    Ok(locks)
}

fn replace_portable(root: &Path, stage: &Path, launch: impl FnOnce() -> Result<()>) -> Result<()> {
    let mut moved = Vec::new();
    let result = (|| {
        for name in [ENGINE, MAIN] {
            let original = root.join(name);
            let backup = stage.join(format!("{name}.bak"));
            let existed = original.try_exists()?;
            if existed {
                ensure!(original.symlink_metadata()?.is_file(), "原程序不是普通文件");
                fs::rename(&original, &backup)?;
            }
            moved.push((original.clone(), backup, existed));
            fs::rename(stage.join(name), &original)?;
        }
        launch()
    })();
    for (original, backup, existed) in moved.into_iter().rev() {
        if result.is_err() {
            if existed {
                fs::rename(&backup, &original).context("恢复失败，旧程序备份仍在更新目录中")?;
            } else {
                let _ = fs::remove_file(original);
            }
        } else if existed {
            let _ = fs::remove_file(backup);
        }
    }
    result
}

fn run_installer(stage: &Path, destination: &Path, extract_only: bool) -> Result<()> {
    let mut target = OsString::from("/DIR=");
    target.push(destination);
    let mut cmd = Command::new(stage.join(SETUP));
    if extract_only {
        cmd.args(["/STARDESKPORTABLE=1", "/NOICONS"]);
    }
    let status = cmd
        .current_dir(stage)
        .args([
            "/SP-",
            "/STARDESKUPDATE=1",
            "/VERYSILENT",
            "/SUPPRESSMSGBOXES",
            "/NORESTART",
            "/NOCLOSEAPPLICATIONS",
            "/NORESTARTAPPLICATIONS",
        ])
        .arg(target)
        .status()?;
    ensure!(status.success(), "安装程序未完成更新");
    Ok(())
}

fn apply() -> Result<()> {
    let exe = std::env::current_exe()?;
    let stage = exe.parent().context("更新目录无效")?;
    let name = stage
        .file_name()
        .and_then(|s| s.to_str())
        .filter(|s| valid_stage(s))
        .context("更新目录无效")?;
    ensure!(exe == stage.join(HELPER), "更新程序路径无效");
    let root = stage.parent().context("程序路径无效")?;
    let mut args = std::env::args().skip(2);
    let parent = Parent::open(args.next().context("缺少进程")?.parse()?, root)?;
    let release: Release = serde_json::from_str(&args.next().context("缺少版本")?)?;
    release.authorize()?;
    let package = crate::config::data_dir()?
        .join("Updates")
        .join(&release.filename);
    let install_in_place = release.installer() && installed(root);
    let locks = if release.installer() {
        let target = stage.join(SETUP);
        let mut out = File::create_new(&target)?;
        let mut input = locked(&package)?;
        ensure!(input.metadata()?.len() == release.size, "文件大小异常");
        io::copy(&mut input, &mut out)?;
        out.sync_all()?;
        drop(out);
        let mut locks = vec![verify(locked(&target)?, &release)?];
        if !install_in_place {
            // Extract the two programs into our private staging folder only.
            // Never register a portable copy or apply settings from another install.
            run_installer(stage, stage, true)?;
            for name in [MAIN, ENGINE] {
                let file = stage.join(name);
                ensure!(file.symlink_metadata()?.is_file(), "安装包缺少程序文件");
                let handle = File::options().read(true).share_mode(1 | 4).open(file)?;
                ensure!(
                    (1..=64 * 1024 * 1024).contains(&handle.metadata()?.len()),
                    "程序大小异常"
                );
                locks.push(handle);
            }
        }
        locks
    } else {
        unpack(verify(locked(&package)?, &release)?, stage)?
    };
    let mut stdout = io::stdout();
    stdout.write_all(&[1])?;
    stdout.flush()?;
    let mut instruction = [0];
    io::stdin().read_exact(&mut instruction)?;
    ensure!(matches!(instruction, [1] | [2]), "更新已取消");
    parent.wait()?;
    let launch = |flag: &str| -> Result<()> {
        let mut cmd = Command::new(root.join(MAIN));
        cmd.current_dir(root).arg(flag).arg(name);
        if instruction == [2] && flag == UPDATED {
            cmd.arg(crate::autostart::LOGON);
        }
        cmd.spawn()?;
        Ok(())
    };
    let result = if install_in_place {
        run_installer(stage, root, false).and_then(|_| launch(UPDATED))
    } else {
        replace_portable(root, stage, || launch(UPDATED))
    };
    drop(locks);
    if result.is_err() {
        launch(FAILED)?;
    }
    Ok(())
}

pub fn run_helper() {
    if apply().is_err() {
        let _ = io::stdout().write_all(&[0]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zip::write::SimpleFileOptions;
    #[test]
    fn portable_only_replaces_executables_and_recovers_from_failure() -> Result<()> {
        let root = crate::config::data_dir()?.join("更新测试 portable");
        let stage = root.join(format!(
            "{PREFIX}{:032x}",
            windows::core::GUID::new()?.to_u128()
        ));
        fs::create_dir_all(&stage)?;
        let media = root.join("Wallpapers/Imports/user.mp4");
        fs::create_dir_all(media.parent().unwrap())?;
        fs::write(&media, "keep")?;
        let package = root.join("update.zip");
        let mut archive = zip::ZipWriter::new(File::create(&package)?);
        for name in [
            MAIN,
            ENGINE,
            "Wallpapers/Imports/user.mp4",
            "Wallpapers/Default/removed.png",
            "../escape",
        ] {
            archive.start_file(name, SimpleFileOptions::default())?;
            archive.write_all(b"new")?;
        }
        drop(archive.finish()?);
        for name in [MAIN, ENGINE] {
            fs::write(root.join(name), "old")?;
        }
        for success in [false, true] {
            let locks = unpack(locked(&package)?, &stage)?;
            let result = replace_portable(&root, &stage, || {
                ensure!(success, "模拟重启失败");
                Ok(())
            });
            assert_eq!(result.is_ok(), success);
            drop(locks);
            for name in [MAIN, ENGINE] {
                assert_eq!(
                    fs::read_to_string(root.join(name))?,
                    if success { "new" } else { "old" }
                );
            }
            assert_eq!(fs::read_to_string(&media)?, "keep");
            assert!(!root.join("Wallpapers/Default").exists());
            assert!(!root.join("escape").exists());
        }
        clean(&stage);
        assert!(!stage.exists());
        assert!(!valid_stage("../Wallpapers"));
        assert!(!valid_stage(".StarDesk-update-.."));
        fs::remove_dir_all(root)?;
        Ok(())
    }
}
