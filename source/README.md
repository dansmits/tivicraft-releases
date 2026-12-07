# Tivicraft

An Android TV app for live TV, guides, recordings and Stremio add-on movies and shows. The interface is drawn
by one Rust library (egui); a thin Java layer hosts it and plays video with Media3.

Tivicraft (called Channelboard until November 2026, which the code and repository still use) is free software under the GNU General Public License version 3 (see `LICENSE`). It has no
connection to TiviMate or Nuvio. Code adapted from NuvioTV is listed in `NOTICE.md`.

Build: see `android/build_apk.sh` (needs the Android SDK/NDK, cargo-ndk, JDK 21 and Gradle).
