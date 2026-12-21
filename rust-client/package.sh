#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
bash rust-client/build-windows.sh
python3 - <<'PY'
from zipfile import ZIP_DEFLATED, ZipFile

with ZipFile('dist/ClipBridge-Windows-x64.zip', 'x', ZIP_DEFLATED) as archive:
    archive.write('dist/ClipBridge.exe', 'ClipBridge.exe')
    archive.write('LICENSE')
    archive.write('THIRD-PARTY-NOTICES.txt')
PY
python3 selfhost.py --source --out dist/ClipBridge-Source.zip
python3 selfhost.py --server --out dist/ClipBridge-Server.zip
