#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
root=$PWD
work="$root/.pilot-ops/winbuild"
mkdir -p "$work/out"
cd "$work"
: "${MONO:=mono}"
: "${MONO_PATH:=/usr/lib/mono/4.5}"
get_package() {
  local name=$1 version=$2 file=$3 hash=$4
  if [[ ! -f "$file" ]]; then
    curl -fsSL "https://api.nuget.org/v3-flatcontainer/$name/$version/$name.$version.nupkg" -o "$file"
  fi
  echo "$hash  $file" | sha256sum -c -
}
get_package qrcoder 1.6.0 qr.zip d84bffe9decf1fa2b8755610407959f998209029c3b6b95a1b282ceb9983a36f
get_package ilrepack 2.0.44 il.zip baa381c5e17130aa80851c4407327725386b0b8d4e91985484b458ef86f63b0c
unzip -p qr.zip lib/net40/QRCoder.dll > QRCoder.dll
unzip -p il.zip tools/ILRepack.exe > ILRepack.exe
common=(-optimize+ -platform:anycpu -r:QRCoder.dll -r:System.Net.Http -r:System.Security -r:System.Runtime.Serialization -r:System.Drawing -r:System.Windows.Forms "$root/windows-app/Client.cs")
"$MONO" "$MONO_PATH/mcs.exe" "${common[@]}" -target:winexe -out:ClipBridge.exe "-resource:$root/windows-app/QR-License.txt,QR-License.txt" "$root/windows-app/App.cs"
"$MONO" "$MONO_PATH/mcs.exe" "${common[@]}" -out:Tests.exe "$root/windows-app/Tests.cs"
"$MONO" Tests.exe
"$MONO" ILRepack.exe /out:out/ClipBridge.exe /target:winexe /internalize "/lib:$MONO_PATH" ClipBridge.exe QRCoder.dll
install -m 644 out/ClipBridge.exe "$root/ClipBridge.exe"
sha256sum "$root/ClipBridge.exe"
