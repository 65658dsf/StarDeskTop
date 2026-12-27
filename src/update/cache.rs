//! Only a successfully installed copy knows which downloads are now obsolete.
use super::{version, VERSION};
use std::{fs, os::windows::fs::MetadataExt, path::Path, thread, time::Duration};
use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;

fn obsolete(name: &str, installed: [u16; 3]) -> bool {
    let Some((number, suffix)) = name
        .strip_prefix("StarDesk-")
        .and_then(|s| s.split_once("-windows-"))
    else {
        return false;
    };
    matches!(
        suffix,
        "x64.zip" | "x86.zip" | "x64-setup.exe" | "x86-setup.exe"
    ) && version(number).is_ok_and(|v| v <= installed)
}

fn direct(meta: &fs::Metadata) -> bool {
    meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 == 0
}

// Never descend into a subdirectory or follow a redirected cache.
fn prune(data: &Path, installed: [u16; 3]) -> bool {
    let cache = data.join("Updates");
    for dir in [data, &cache] {
        if !dir
            .symlink_metadata()
            .is_ok_and(|m| m.is_dir() && direct(&m))
        {
            return false;
        }
    }
    let Ok(entries) = fs::read_dir(cache) else {
        return false;
    };
    let mut retry = false;
    for entry in entries.flatten() {
        if !entry
            .file_name()
            .to_str()
            .is_some_and(|s| obsolete(s, installed))
        {
            continue;
        }
        if entry
            .metadata()
            .is_ok_and(|m| m.is_file() && direct(&m) && !m.permissions().readonly())
        {
            retry |= fs::remove_file(entry.path()).is_err();
        }
    }
    retry
}

pub fn cleanup() {
    let (Ok(data), Ok(installed)) = (crate::config::data_dir(), version(VERSION)) else {
        return;
    };
    // A manually launched Setup can hold its own EXE until just after ssDone.
    // Never block the UI. A later successful startup can retry longer locks.
    for attempt in 0..=20 {
        if attempt > 0 {
            thread::sleep(Duration::from_millis(250));
        }
        if !prune(&data, installed) {
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::fs::OpenOptionsExt;

    #[test]
    fn only_completed_windows_packages_up_to_the_running_version() {
        let installed = [1, 9, 0];
        for name in [
            "StarDesk-1.0.1-windows-x64.zip",
            "StarDesk-1.8.99-windows-x86.zip",
            "StarDesk-1.9.0-windows-x86-setup.exe",
            "StarDesk-1.9.0-windows-x64-setup.exe",
        ] {
            assert!(obsolete(name, installed), "{name}");
        }
        for name in [
            "StarDesk-1.10.0-windows-x64.zip",
            "StarDesk-1.9.1-windows-x86-setup.exe",
            "StarDesk-1.0.1-windows-x64.zip.123.part",
            "StarDesk-1.0.1-windows-x64-setup.exe.bak",
            "StarDesk-1.0.1-macos-universal.zip",
            "StarDesk-1.0.1-windows-x64.exe",
            "StarDesk-1.0.01-windows-x86.zip",
            "StarDesk-1.0.1-rc1-windows-x64.zip",
            "MyStarDesk-1.0.1-windows-x64.zip",
        ] {
            assert!(!obsolete(name, installed), "{name}");
        }
    }

    #[test]
    fn locked_setup_can_be_retried_without_touching_other_files() -> anyhow::Result<()> {
        let data = crate::config::data_dir()?.join("cleanup");
        let cache = data.join("Updates");
        let nested = cache.join("StarDesk-1.0.0-windows-x64.zip");
        fs::create_dir_all(&nested)?;
        let setup = cache.join("StarDesk-1.0.4-windows-x64-setup.exe");
        let old = cache.join("StarDesk-1.0.3-windows-x64.zip");
        let keep = [
            cache.join("StarDesk-1.0.5-windows-x64-setup.exe"),
            cache.join("own.zip"),
            nested.join("StarDesk-1.0.1-windows-x86.zip"),
            data.join("StarDesk-1.0.2-windows-x86.zip"),
        ];
        for file in [&setup, &old].into_iter().chain(&keep) {
            fs::write(file, "test")?;
        }
        let lock = fs::File::options().read(true).share_mode(1).open(&setup)?;
        assert!(prune(&data, [1, 0, 4]));
        assert!(!old.exists() && setup.is_file());
        drop(lock);
        assert!(!prune(&data, [1, 0, 4]));
        assert!(!setup.exists());
        for file in keep {
            assert_eq!(fs::read_to_string(file)?, "test");
        }
        fs::remove_dir_all(data)?;
        Ok(())
    }
}
