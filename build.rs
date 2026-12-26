use std::{env, fs, path::PathBuf, process::Command};

fn resource_compiler() -> PathBuf {
    // Cargo can locate MSVC even outside a Developer PowerShell. Find the SDK
    // resource compiler as well, so a plain cargo build embeds the icon.
    let kits = PathBuf::from(env::var_os("ProgramFiles(x86)").unwrap_or_default())
        .join("Windows Kits/10/bin");
    fs::read_dir(kits)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path().join("x64/rc.exe"))
        .filter(|p| p.is_file())
        .max()
        .unwrap_or_else(|| "rc.exe".into())
}

fn main() {
    println!("cargo:rerun-if-changed=ui");
    println!("cargo:rerun-if-changed=app.rc");
    println!("cargo:rerun-if-changed=app.manifest");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let version = env::var("CARGO_PKG_VERSION").unwrap();
    let manifest = out.join("app.manifest");
    let resource = out.join("app.rc");
    fs::write(
        &manifest,
        fs::read_to_string("app.manifest")
            .unwrap()
            .replace("@VERSION@", &version),
    )
    .unwrap();
    let manifest = manifest.to_string_lossy().replace('\\', "/");
    let rc = fs::read_to_string("app.rc")
        .unwrap()
        .replace("@VERSION@", &version)
        .replace("@VERSION_WORDS@", &version.replace('.', ","))
        .replace("app.manifest", &manifest);
    fs::write(&resource, rc).unwrap();
    println!("cargo:rerun-if-changed=src/glass.hlsl");
    let fxc = resource_compiler().with_file_name("fxc.exe");
    for (profile, entry) in [
        ("vs_5_0", "vertex"),
        ("vs_5_0", "desktop"),
        ("ps_5_0", "glass"),
        ("ps_5_0", "video"),
        ("ps_5_0", "picture"),
    ] {
        let status = Command::new(&fxc)
            .args(["/nologo", "/O3", "/T", profile, "/E", entry, "/Fo"])
            .arg(out.join(format!("{entry}.cso")))
            .arg("src/glass.hlsl")
            .status()
            .expect("Install the Windows SDK shader compiler fxc.exe");
        assert!(status.success(), "shader compilation failed");
    }
    let mut files = vec![];
    for root in ["ui/images", "ui/videos"] {
        for e in fs::read_dir(root)
            .unwrap()
            .flatten()
            .filter(|e| e.path().is_file())
        {
            let path = e.path();
            let name = path
                .strip_prefix("ui")
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            let full = path.canonicalize().unwrap();
            files.push(format!("({name:?}, include_bytes!({full:?}) as &[u8]),"));
        }
    }
    files.sort();
    fs::write(out.join("assets.rs"), format!("&[{}]", files.join("\n"))).unwrap();
    let gnu = env::var("CARGO_CFG_TARGET_ENV").unwrap() == "gnu";
    for bin in ["stardesk", "StarDeskEngine"] {
        let res = out.join(bin).with_extension(if gnu { "o" } else { "res" });
        let mut rc = if gnu {
            Command::new("windres")
        } else {
            Command::new(resource_compiler())
        };
        if bin == "StarDeskEngine" {
            rc.arg(if gnu {
                "-DSTARDESK_ENGINE"
            } else {
                "/dSTARDESK_ENGINE"
            });
        }
        let compiled = if gnu {
            rc.arg(&resource)
                .args(["-O", "coff", "-o"])
                .arg(&res)
                .status()
        } else {
            rc.args(["/nologo", "/fo"])
                .arg(&res)
                .arg(&resource)
                .status()
        };
        if compiled.is_ok_and(|s| s.success()) {
            if !gnu {
                println!("cargo:rustc-link-arg-bin={bin}=/MANIFEST:NO");
            }
            println!("cargo:rustc-link-arg-bin={bin}={}", res.display());
        } else {
            panic!("Failed to embed the Windows version, manifest and icon in {bin}");
        }
    }
}
