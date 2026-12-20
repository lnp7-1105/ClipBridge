#!/usr/bin/env bash
# Run on a Mac only after checking the unsigned templates.
set -euo pipefail
cd "$(dirname "$0")"
if [[ $(uname -s) != Darwin ]] || ! command -v shortcuts >/dev/null; then
  echo '需要 macOS 和系统 shortcuts 命令。' >&2
  exit 2
fi
for name in 剪桥临传1.0 剪桥历史1.0; do
  [[ -s "dist/$name-unsigned.shortcut" && ! -e "dist/$name.shortcut" ]] || {
    echo "请先检查 $name 的输入文件和输出路径，避免覆盖。" >&2
    exit 2
  }
done
for name in 剪桥临传1.0 剪桥历史1.0; do
  shortcuts sign --mode anyone --input "dist/$name-unsigned.shortcut" --output "dist/$name.shortcut"
  test -s "dist/$name.shortcut"
done
