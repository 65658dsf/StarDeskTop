#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/.."
version=$(cargo metadata --locked --format-version 1 --no-deps | python3 -c 'import json,sys;print(json.load(sys.stdin)["packages"][0]["version"])')
[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || exit 1
export MACOSX_DEPLOYMENT_TARGET=13.0
mkdir -p dist target
work=$(mktemp -d "$PWD/target/package-mac.XXXXXXXX")
stage="$work/stage"
app="$stage/StarDesk.app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources" "$work/StarDesk.iconset"
sed "s/@VERSION@/$version/g" macos/Info.plist > "$app/Contents/Info.plist"
plutil -lint "$app/Contents/Info.plist"
python3 - "$work/art.png" <<'PY'
from pathlib import Path
import struct,sys
icon = Path("ui/app.ico").read_bytes()
for i in range(struct.unpack_from("<H",icon,4)[0]):
    w,h,_,_,_,_,size,start = struct.unpack_from("<4B2H2I",icon,6+i*16)
    if w == h == 0 and icon[start:start+4] == b"\x89PNG":
        Path(sys.argv[1]).write_bytes(icon[start:start+size])
        break
else:
    raise ValueError("Missing high-resolution icon")
PY
for size in 16 32 128 256 512; do
    sips -z "$size" "$size" "$work/art.png" --out "$work/StarDesk.iconset/icon_$size""x$size.png" >/dev/null
    sips -z "$((size*2))" "$((size*2))" "$work/art.png" --out "$work/StarDesk.iconset/icon_$size""x$size@2x.png" >/dev/null
done
iconutil -c icns "$work/StarDesk.iconset" -o "$app/Contents/Resources/StarDesk.icns"
mkdir -p "$work/hooks"
cp scripts/macos-preinstall "$work/hooks/preinstall"
cp scripts/macos-postinstall "$work/hooks/postinstall"
chmod 755 "$work/hooks/preinstall" "$work/hooks/postinstall"
cp docs/{usage.md,Lucide-LICENSE.txt,ThirdPartyNotices.txt} "$stage/"
for cpu in arm64 x86_64; do
    triple=x86_64-apple-darwin
    if [ "$cpu" = arm64 ]; then triple=aarch64-apple-darwin; fi
    cargo build --release --locked --lib --target "$triple"
    xcrun swiftc -swift-version 5 -parse-as-library -O -target "$cpu-apple-macos13.0" \
        -import-objc-header macos/StarDeskCore.h macos/*.swift \
        "target/$triple/release/libstardesk_core.a" -o "$work/$cpu"
    xcrun strip -x "$work/$cpu"
done
lipo -create "$work/arm64" "$work/x86_64" -output "$work/universal"
for kind in arm64 x64 universal; do
    case "$kind" in
        arm64) binary=arm64; archs=arm64; hosts=arm64 ;;
        x64) binary=x86_64; archs=x86_64; hosts=x86_64 ;;
        universal) binary=universal; archs='x86_64 arm64'; hosts='x86_64,arm64' ;;
    esac
    prefix="StarDesk-$version-macos-$kind"
    exe="$app/Contents/MacOS/StarDesk"
    cp "$work/$binary" "$exe"
    codesign --force --sign - --timestamp=none "$app"
    codesign --verify --strict "$app"
    lipo "$exe" -verify_arch $archs
    test "$(lipo -archs "$exe" | wc -w)" -eq "$(echo "$archs" | wc -w)"
    echo "$prefix: $(lipo -archs "$exe")"
    if [[ "$kind" = universal ]]; then
        ditto -c -k --norsrc --noextattr "$stage" "dist/$prefix.zip"
        ditto -x -k "dist/$prefix.zip" "$work/unpacked"
        codesign --verify --strict "$work/unpacked/StarDesk.app"
        "$work/unpacked/StarDesk.app/Contents/MacOS/StarDesk" --self-test
        "$work/unpacked/StarDesk.app/Contents/MacOS/StarDesk" --test-upgrade "$PWD/dist/$prefix.zip"
    fi
    # Make the app a non-relocatable component so an upgrade cannot overwrite
    # a portable copy with the same bundle identifier somewhere else.
    dest="$work/$kind-pkg"
    mkdir "$dest"
    pkgbuild --analyze --root "$stage" "$dest/components.plist"
    plutil -replace 0.BundleIsRelocatable -bool false "$dest/components.plist"
    pkgbuild --root "$stage" --scripts "$work/hooks" --component-plist "$dest/components.plist" --identifier cn.xzncraft.StarDesk.pkg \
        --version "$version" --install-location /Applications/StarDesk "$dest/application.pkg"
    cat > "$dest/Distribution.xml" <<EOF
<installer-gui-script minSpecVersion="2">
  <title>StarDesk $version</title>
  <options customize="never" hostArchitectures="$hosts"/>
  <domains enable_anywhere="false" enable_currentUserHome="true" enable_localSystem="false"/>
  <volume-check><allowed-os-versions><os-version min="13.0"/></allowed-os-versions></volume-check>
  <choices-outline><line choice="main"/></choices-outline>
  <choice id="main" visible="false"><pkg-ref id="cn.xzncraft.StarDesk.pkg"/></choice>
  <pkg-ref id="cn.xzncraft.StarDesk.pkg" version="$version">application.pkg</pkg-ref>
</installer-gui-script>
EOF
    productbuild --distribution "$dest/Distribution.xml" --package-path "$dest" "dist/$prefix.pkg"
    pkgutil --expand-full "dist/$prefix.pkg" "$dest/expanded"
    payload="$dest/expanded/application.pkg/Payload"
    cmp "$exe" "$payload/StarDesk.app/Contents/MacOS/StarDesk"
    test ! -e "$payload/Wallpapers"
    codesign --verify --strict "$payload/StarDesk.app"
    if [[ "$kind" = universal || "$binary" = "$(uname -m)" ]]; then
        "$payload/StarDesk.app/Contents/MacOS/StarDesk" --self-test
        "$payload/StarDesk.app/Contents/MacOS/StarDesk" --test-upgrade "$PWD/dist/$prefix.pkg"
    fi
done
