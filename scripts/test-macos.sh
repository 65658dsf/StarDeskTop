#!/bin/bash
# Exercise the actual installer and GUI only in a clean hosted runner account.
set -euo pipefail
[[ "$(uname -s)" = Darwin && "$GITHUB_ACTIONS" = true && "$RUNNER_ENVIRONMENT" = github-hosted ]]
cd "$(dirname "$0")/.."
pkg=$(echo "$PWD"/dist/StarDesk-*-macos-universal.pkg)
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
import os
import errno
import uuid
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
            # Detach the same child twice, then verify EOF still cleans up
            # an attached session. The GUI is never restarted by this test.
            writer = player.stdin
            for command in [b'pause\n', b'play\n']:
                key = str(uuid.uuid4()).upper()
                fifo = Path(os.environ['TMPDIR'], 'StarDesk-' + key)
                os.mkfifo(fifo, 0o600)
                try:
                    writer.write(('keep ' + key + '\n').encode())
                    writer.close()
                    time.sleep(0.5)
                    deadline = time.monotonic() + 8
                    while True:
                        assert player.poll() is None
                        try:
                            fd = os.open(fifo, os.O_WRONLY | os.O_NONBLOCK)
                            break
                        except OSError as e:
                            if e.errno != errno.ENXIO or time.monotonic() > deadline:
                                raise
                            time.sleep(0.05)
                    writer = os.fdopen(fd, 'wb')
                    writer.write(command)
                    writer.flush()
                    time.sleep(0.3)
                    assert player.poll() is None
                finally:
                    fifo.unlink(missing_ok=True)
            writer.close()
            assert player.wait(timeout=15) == 0
        finally:
            if player.poll() is None:
                player.kill()
    print('Verified desktop process lifecycle for', asset)
PY

# Simulate deleting the whole library (including the initialization marker)
# before a manual upgrade. Only this disposable runner's test files are used.
test "$PWD" = "$HOME/Applications/StarDesk"
mv Wallpapers saved-wallpapers
installer -pkg "$pkg" -target CurrentUserHomeDirectory
test -f Wallpapers/.defaults-initialized
test ! -e Wallpapers/Default
"$exe" --install-wallpapers
test ! -e Wallpapers/Default
echo "Skipped default wallpapers after full library deletion on upgrade"

# The installer helper also handles user libraries predating the marker.
mv Wallpapers updated-library
mkdir -p Wallpapers/Imports/personal
printf 'keep' > Wallpapers/Imports/personal/video.mp4
"$exe" --install-wallpapers
test -f Wallpapers/.defaults-initialized
test ! -e Wallpapers/Default
test "$(cat Wallpapers/Imports/personal/video.mp4)" = keep
echo "Skipped default wallpapers for pre-existing imports"
