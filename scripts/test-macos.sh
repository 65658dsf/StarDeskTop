#!/bin/bash
# Exercise the actual installer and GUI only in a clean hosted runner account.
set -euo pipefail
[[ "$(uname -s)" = Darwin && "$GITHUB_ACTIONS" = true && "$RUNNER_ENVIRONMENT" = github-hosted ]]
cd "$(dirname "$0")/.."
pkg=$(echo dist/StarDesk-*-macos-universal.pkg)
installer -dominfo -pkg "$pkg"
installer -pkg "$pkg" -target CurrentUserHomeDirectory
cd "$HOME/Applications/StarDesk"
codesign --verify --strict StarDesk.app
exe=StarDesk.app/Contents/MacOS/StarDesk
test -s Wallpapers/Default/videos/ningning-bridal.mp4
"$exe" --self-test
if [[ "$(uname -m)" = arm64 ]] && arch -x86_64 /usr/bin/true 2>/dev/null; then
    arch -x86_64 "$exe" --self-test
    echo "Intel self-test completed under Rosetta"
fi
python3 - <<'PY'
from pathlib import Path
import subprocess
import time

exe = 'StarDesk.app/Contents/MacOS/StarDesk'
subprocess.run([exe, '--ui-test'], check=True, timeout=50)
for asset in ['videos/ningning-bridal.mp4', 'images/moon.png']:
    media = Path('Wallpapers/Default', asset).resolve(strict=True)
    with subprocess.Popen([exe, '--desktop', str(media), 'mute'], stdin=subprocess.PIPE) as player:
        try:
            time.sleep(2)
            for cmd in [b'pause\n', b'play\n']:
                player.stdin.write(cmd)
                player.stdin.flush()
                time.sleep(0.5)
            assert player.poll() is None
            player.stdin.close()
            assert player.wait(timeout=15) == 0
        finally:
            if player.poll() is None:
                player.kill()
    print('Verified desktop process lifecycle for', asset)
PY
