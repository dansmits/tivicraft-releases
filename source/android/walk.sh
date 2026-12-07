#!/usr/bin/env bash
# android/walk.sh <package> <prefix> <key>...   Launches the app, then presses each key and captures after each.
# Keys are adb names without KEYCODE_ (DPAD_LEFT, BACK, DPAD_CENTER, MENU); "sleepN" waits N seconds.
set -euo pipefail
cd "$(dirname "$0")/.."; mkdir -p shots
ADB="$HOME/Android/Sdk/platform-tools/adb -s ${TV:-$(sed -n 's/#.*//; s/[[:space:]]//g; /./{p;q}' android/tvs.txt 2>/dev/null)}"
pkg=$1; prefix=$2; shift 2
$ADB shell am force-stop "$pkg"
$ADB shell monkey -p "$pkg" -c android.intent.category.LEANBACK_LAUNCHER 1 >/dev/null 2>&1
sleep 12
n=0
snap() { $ADB exec-out screencap -p > "shots/${prefix}_$(printf %02d $n)_$1.png"; python3 -c "
from PIL import Image
import sys
p='shots/${prefix}_$(printf %02d $n)_$1.png'
Image.open(p).resize((1280,720)).save(p)"; n=$((n+1)); }
snap launch
for k in "$@"; do
  case $k in sleep*) sleep "${k#sleep}"; continue;; esac
  $ADB shell input keyevent KEYCODE_$k; sleep 2.5; snap "$k"
done
