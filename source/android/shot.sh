#!/usr/bin/env bash
# Capture the TV screen to shots/<name>.png
set -euo pipefail
cd "$(dirname "$0")/.."; mkdir -p shots
$HOME/Android/Sdk/platform-tools/adb -s "${TV:-$(sed -n 's/#.*//; s/[[:space:]]//g; /./{p;q}' android/tvs.txt 2>/dev/null)}" exec-out screencap -p > "shots/${1:?name}.png"
