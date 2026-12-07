#!/usr/bin/env bash
# Build the Rust library and the APK, and optionally install it on the TVs.
#
#   android/build_apk.sh            64-bit ARM (Shield) and 32-bit ARM (Onn 4K and other 32-bit boxes)
#   android/build_apk.sh all        also x86_64, for emulators
#   android/build_apk.sh arm64      64-bit ARM only. Android keeps an app on the ABI it was first installed
#                                   as, so this is how to move a 64-bit TV off 32-bit without uninstalling.
#   android/build_apk.sh install    then install on every TV in android/tvs.txt
#   android/build_apk.sh install-only   install the last build without building
#
# android/tvs.txt lists one TV per line as address:port; # starts a comment. It isn't in git.
# TV=192.168.1.50:5555 installs on that one TV instead.
set -euo pipefail
cd "$(dirname "$0")/.."
export PATH=$HOME/.cargo/bin:$PATH ANDROID_NDK_HOME=${ANDROID_NDK_HOME:-$HOME/Android/Sdk/ndk/30.0.16248370}
export JAVA_HOME=${JAVA_HOME:-$HOME/.local/opt/jdk-21.0.13+9} ANDROID_HOME=${ANDROID_HOME:-$HOME/Android/Sdk}
ADB=$ANDROID_HOME/platform-tools/adb
APK=android/build/outputs/apk/debug/channelboard-tv-debug.apk
TARGETS=(-t arm64-v8a -t armeabi-v7a); BUILD=1; INSTALL=0
for a in "$@"; do case $a in
  all) TARGETS=(-t arm64-v8a -t armeabi-v7a -t x86_64) ;;
  arm64) TARGETS=(-t arm64-v8a) ;;
  install) INSTALL=1 ;;
  install-only) INSTALL=1; BUILD=0 ;;
  *) echo "Unknown argument: $a" >&2; exit 2 ;;
esac; done

if [ $BUILD = 1 ]; then
  # Start clean, so a library left from an earlier build for another ABI never ends up in the APK.
  rm -rf android/jniLibs
  cargo ndk "${TARGETS[@]}" -o android/jniLibs rustc --release --lib --crate-type cdylib
  $HOME/.local/opt/gradle-9.9.1/bin/gradle -p android assembleDebug
  echo "APK: $APK"
fi

if [ $INSTALL = 1 ]; then
  if [ -n "${TV:-}" ]; then TVS=("$TV")
  elif [ -f android/tvs.txt ]; then mapfile -t TVS < <(sed 's/#.*//; s/[[:space:]]//g; /^$/d' android/tvs.txt)
  else echo "List your TVs in android/tvs.txt, or give TV=address:port" >&2; exit 2
  fi
  failed=0
  for tv in "${TVS[@]}"; do
    echo "== $tv"
    if ! $ADB connect "$tv" | grep -q "connected"; then echo "   not reachable"; failed=1; continue; fi
    # Never uninstall to get past a signing mismatch: that wipes the TV's playlists, add-ons and keys.
    if $ADB -s "$tv" install -r "$APK"; then
      echo "   installed ($($ADB -s "$tv" shell getprop ro.product.model | tr -d '\r'), $($ADB -s "$tv" shell getprop ro.product.cpu.abilist | tr -d '\r'))"
    else
      echo "   install failed"; failed=1
    fi
  done
  exit $failed
fi
