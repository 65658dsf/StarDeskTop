"""Publish a single backward-compatible manifest after verifying all six packages."""
import hashlib
import json
from pathlib import Path
import re
import tomllib
import zipfile

ROOT = Path(__file__).resolve().parent.parent
DIST = ROOT / "dist"
MEDIA = (ROOT / "scripts/media.txt").read_text().splitlines()


def check(condition, message):
    if not condition:
        raise ValueError(message)


def sha(path):
    with path.open("rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def verify_zip(path, mac):
    with zipfile.ZipFile(path) as archive:
        names = [f.filename for f in archive.infolist() if not f.is_dir()]
        required = {"usage.md", "ThirdPartyNotices.txt", "Lucide-LICENSE.txt"}
        for media in MEDIA:
            member = "Wallpapers/Default/" + media
            required.add(member)
            with archive.open(member) as file:
                check(hashlib.file_digest(file, "sha256").hexdigest() == sha(ROOT / "ui" / media), member)
        if mac:
            required.update({"StarDesk.app/Contents/" + f for f in [
                "MacOS/StarDesk", "Info.plist", "Resources/StarDesk.icns", "_CodeSignature/CodeResources"]})
            check(archive.getinfo("StarDesk.app/Contents/MacOS/StarDesk").external_attr >> 16 & 0o111, "Mac executable bit")
        else:
            required.update(["StarDesk.exe", "StarDeskEngine.exe"])
        check(len(names) == len(required) and set(names) == required, f"Unexpected contents: {names}")
        check(archive.testzip() is None, "Invalid ZIP")


def main():
    version = tomllib.loads((ROOT / "Cargo.toml").read_text(encoding="utf-8"))["package"]["version"]
    check(re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+", version), "Invalid release")
    packages = {}
    sums = []
    for key, suffix in [
        ("windows_portable", "windows-x64.zip"),
        ("windows_installer", "windows-x64-setup.exe"),
        ("macos_portable", "macos-universal.zip"),
        ("macos_arm64_installer", "macos-arm64.pkg"),
        ("macos_x64_installer", "macos-x64.pkg"),
        ("macos_universal_installer", "macos-universal.pkg"),
    ]:
        path = DIST / f"StarDesk-{version}-{suffix}"
        size = path.stat().st_size
        check(40 * 1024**2 < size < 512 * 1024**2, f"Unexpected size for {path}")
        if path.suffix == ".zip":
            verify_zip(path, key.startswith("macos"))
        else:
            with path.open("rb") as file:
                magic = b"xar!" if path.suffix == ".pkg" else b"MZ"
                check(file.read(len(magic)) == magic, f"Invalid installer {path}")
        digest = sha(path)
        packages[key] = {"filename": path.name, "size": size, "sha256": digest}
        sums.append(f"{digest}  {path.name}\n")
    # 1.0.0 reads just these top-level properties and always requests the Windows ZIP.
    manifest = {"version": version, **packages["windows_portable"], "packages": packages}
    (DIST / "latest.json").write_text(json.dumps(manifest, indent=2) + "\n", encoding="ascii", newline="\n")
    (DIST / "SHA256SUMS.txt").write_text("".join(sums), encoding="ascii", newline="\n")
    print("".join(sums))


if __name__ == "__main__":
    main()
