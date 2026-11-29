#!/usr/bin/env bash
# Usage: installer/build.sh <x64|arm64> <dir holding blinkengraphs.exe and blinkengraphs-tray.exe> <out dir> [version]
set -euo pipefail
arch=$1 bin=$2 out=$3
here=$(cd "$(dirname "$0")" && pwd)
version=${4:-$(cargo pkgid -p blinkengraphs | sed 's/.*[#@]//')}
command -v wix >/dev/null || dotnet tool install --global wix --version 7.0.1
export PATH="$PATH:$HOME/.dotnet/tools"
# WiX v7 refuses every command until its EULA is accepted; see https://docs.firegiant.com/wix/osmf/
wix eula accept wix7
wix extension add -g WixToolset.UI.wixext/7.0.1 WixToolset.Util.wixext/7.0.1
mkdir -p "$out"
brand="$out/brand"
cargo run --quiet --release -p brand -- "$here/../spec/brand/icon.svg" "$brand"
wix build "$here/blinkengraphs.wxs" -arch "$arch" -acceptEula wix7 \
  -ext WixToolset.UI.wixext -ext WixToolset.Util.wixext \
  -d Version="$version" -d Bin="$bin" -d License="$here/license.rtf" -d Brand="$brand" \
  -o "$out/blinkengraphs-$arch.msi"
