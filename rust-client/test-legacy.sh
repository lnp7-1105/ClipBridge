#!/usr/bin/env bash
# Execute the existing PowerShell test's C# harness on Linux, never the GUI.
set -euo pipefail
cd "$(dirname "$0")/.."
work=$(mktemp -d)
trap 'rm -f "$work/Contract.cs" "$work/Contract.exe"; rmdir "$work"' EXIT
sed -n '/^using System;$/,/^}$/p' windows-app/TextContract.ps1 > "$work/Contract.cs"
cat >> "$work/Contract.cs" <<'CS'
class Entry {
    static int Main(string[] args) {
        try {
            new TextContract().Verify(args[0]);
            Console.WriteLine("ok");
            return 0;
        } catch {return 1;}
    }
}
CS
export MONO="${MONO:-mono}"
if [[ -n "${MONO_PATH:-}" && -f "$MONO_PATH/mcs.exe" ]]; then
  "$MONO" "$MONO_PATH/mcs.exe" -r:System.Net.Http "$work/Contract.cs"
else
  mcs -r:System.Net.Http "$work/Contract.cs"
fi
export CLIPBRIDGE_MONO_CONTRACT="$work/Contract.exe" CLIPBRIDGE_TEXT_E2E=1 CLIPBRIDGE_LITE=1
node --test --test-name-pattern 'merged Windows' pilot.test.mjs
