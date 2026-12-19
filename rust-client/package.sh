#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
test "$(git branch --show-current)" = dev/rust-windows
git diff --quiet HEAD --
git merge-base --is-ancestor 2b9c9be HEAD
test "$(git rev-parse v1.0.0^{commit})" = "$(git rev-parse 2455ad3)"
bash rust-client/build-windows.sh
mkdir -p dist
work=$(mktemp -d "$PWD/dist/package.XXXXXX")
mkdir -p "$work/ClipBridge"
git archive HEAD pilot.mjs cloud.mjs text-session.mjs resident.mjs pairing.mjs pair.html cloud-keys.mjs cloud-client.mjs relay.mjs history.mjs | tar xf - -C "$work/ClipBridge"
(cd "$work/ClipBridge"; sha256sum *.mjs pair.html > SHA256SUMS; sha256sum -c SHA256SUMS)
tar czf dist/ClipBridge-Server-1.1.tar.gz -C "$work" ClipBridge
git bundle create dist/ClipBridge-1.1.bundle refs/heads/main refs/heads/dev/rust-windows refs/tags/v1.0.0
git bundle verify dist/ClipBridge-1.1.bundle
git archive --format=zip --output=dist/ClipBridge-Source-1.1.zip HEAD
git log --format='%H %s' HEAD >dist/COMMITS.txt
cp shortcuts/dist/剪桥临传1.1{,-unsigned}.shortcut dist/
cp rust-client/{README.md,验证与交接.md} dist/
cp shortcuts/v11.md dist/iPhone.md
(cd dist
sha256sum ClipBridge-1.1-x64.exe ClipBridge-Server-1.1.tar.gz ClipBridge-1.1.bundle ClipBridge-Source-1.1.zip 剪桥临传1.1.shortcut 剪桥临传1.1-unsigned.shortcut COMMITS.txt README.md 验证与交接.md iPhone.md > SHA256SUMS
python3 - <<'PY'
from pathlib import Path
from zipfile import ZipFile, ZIP_DEFLATED
with ZipFile('ClipBridge-1.1-offline.zip','w',compression=ZIP_DEFLATED) as z:
    z.write('SHA256SUMS')
    for line in Path('SHA256SUMS').read_text().splitlines():
        z.write(line.split('  ',1)[1])
PY
sha256sum ClipBridge-1.1-offline.zip)
