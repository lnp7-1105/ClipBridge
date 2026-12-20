#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"
target=x86_64-pc-windows-gnu
if ! command -v x86_64-w64-mingw32-gcc >/dev/null; then
  echo "需要 MinGW-w64 x86_64 交叉工具链，见 README.md" >&2
  exit 2
fi
if ! rustup target list --installed | grep -Fxq "$target"; then
  rustup target add "$target"
fi
cargo build --release --locked --target "$target"
mkdir -p ../dist
install -m 644 "target/$target/release/clipbridge.exe" ../dist/ClipBridge-1.0.0-x64.exe
sha256sum ../dist/ClipBridge-1.0.0-x64.exe
