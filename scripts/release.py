"""Publish a single backward-compatible manifest after verifying every package."""
import base64
import hashlib
import os
import subprocess
import sys
import struct
import tempfile
import json
from pathlib import Path
import re
import tomllib
import zipfile

ROOT = Path(__file__).resolve().parent.parent
DIST = ROOT / "dist"
MEDIA = json.loads((ROOT / "scripts/media.json").read_text())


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
        if mac:
            required.update({"StarDesk.app/Contents/" + f for f in [
                "MacOS/StarDesk", "Info.plist", "Resources/StarDesk.icns", "_CodeSignature/CodeResources"]})
            check(archive.getinfo("StarDesk.app/Contents/MacOS/StarDesk").external_attr >> 16 & 0o111, "Mac executable bit")
        else:
            required.update(["StarDesk.exe", "StarDeskEngine.exe"])
        check(len(names) == len(required) and set(names) == required, f"Unexpected contents: {names}")
        check(archive.testzip() is None, "Invalid ZIP")
        if not mac:
            expected = 0x014C if path.name.endswith("-windows-x86.zip") else 0x8664
            for name in ("StarDesk.exe", "StarDeskEngine.exe"):
                data = archive.read(name)
                offset, = struct.unpack_from("<I", data, 0x3C)
                signature, machine = struct.unpack_from("<4sH", data, offset)
                check(data[:2] == b"MZ" and signature == b"PE\0\0" and machine == expected,
                      f"Wrong executable architecture for {path.name}/{name}")


def sign_packages(version, packages):
    # Keep the signing key off build hosts and out of logs/command lines.
    key = base64.b64decode(os.environ.pop("STARDESK_UPDATE_SIGNING_KEY"), validate=True)
    pinned = base64.b64decode((ROOT / "src/update-key.txt").read_text().strip(), validate=True)
    public = subprocess.check_output(
        ["openssl", "pkey", "-inform", "DER", "-pubout", "-outform", "DER"], input=key)
    check(public == bytes.fromhex("302a300506032b6570032100") + pinned, "Wrong Ed25519 release key")
    with tempfile.TemporaryDirectory() as stage:
        message = Path(stage) / "package"
        for item in packages.values():
            content = (f"StarDesk update v1\n{version}\n{item['filename']}\n"
                       f"{item['size']}\n{item['sha256']}\n")
            message.write_bytes(content.encode("ascii"))
            signature = subprocess.check_output([
                "openssl", "pkeyutl", "-sign", "-rawin", "-inkey", "/dev/stdin",
                "-keyform", "DER", "-in", str(message)], input=key)
            check(len(signature) == 64, "Invalid signature")
            item["signature"] = base64.b64encode(signature).decode("ascii")


def main():
    version = tomllib.loads((ROOT / "Cargo.toml").read_text(encoding="utf-8"))["package"]["version"]
    check(re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+", version), "Invalid release")
    for asset in MEDIA["files"]:
        media = ROOT / "ui" / asset["path"]
        check(media.stat().st_size == asset["size"] and sha(media) == asset["sha256"], f"Media mismatch: {media}")
    packages = {}
    sums = []
    for key, suffix in [
        ("windows_portable", "windows-x64.zip"),
        ("windows_installer", "windows-x64-setup.exe"),
        ("windows_x86_portable", "windows-x86.zip"),
        ("windows_x86_installer", "windows-x86-setup.exe"),
        ("macos_portable", "macos-universal.zip"),
        ("macos_arm64_installer", "macos-arm64.pkg"),
        ("macos_x64_installer", "macos-x64.pkg"),
        ("macos_universal_installer", "macos-universal.pkg"),
    ]:
        path = DIST / f"StarDesk-{version}-{suffix}"
        size = path.stat().st_size
        check(256 * 1024 < size < 15 * 1024**2, f"Unexpected size for {path}")
        if path.suffix == ".zip":
            verify_zip(path, key.startswith("macos"))
        else:
            with path.open("rb") as file:
                magic = b"xar!" if path.suffix == ".pkg" else b"MZ"
                check(file.read(len(magic)) == magic, f"Invalid installer {path}")
        digest = sha(path)
        packages[key] = {"filename": path.name, "size": size, "sha256": digest}
        sums.append(f"{digest}  {path.name}\n")
    if "--sign" in sys.argv:
        sign_packages(version, packages)
    # 1.0.0 reads just these top-level properties and always requests the Windows ZIP.
    manifest = {"version": version, **packages["windows_portable"], "packages": packages}
    (DIST / "latest.json").write_text(json.dumps(manifest, indent=2) + "\n", encoding="ascii", newline="\n")
    (DIST / "SHA256SUMS.txt").write_text("".join(sums), encoding="ascii", newline="\n")
    print("".join(sums))


if __name__ == "__main__":
    main()
