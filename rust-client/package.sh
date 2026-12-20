#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
bash rust-client/build-windows.sh
python3 selfhost.py --source --out dist/ClipBridge-Source-1.0.0.zip
python3 selfhost.py --server --out dist/ClipBridge-Server-1.0.0.zip
