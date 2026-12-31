#!/usr/bin/env bash
set -euo pipefail
pkg=app.minternet.browser
marker="/sdcard/Android/data/$pkg/files/publisher-upgrade-marker"
meta(){ adb shell dumpsys package "$pkg"; }
version(){ meta | awk '/versionCode=/{split($0,a,"versionCode=");split(a[2],v," "); if(!x++)print v[1]}'; }
install_time(){ meta | awk '/firstInstallTime=/{if(!x++)print}'; }
focus(){ adb shell dumpsys activity activities | grep -E 'topResumedActivity|mResumedActivity' | head -n 1 || true; }
launch(){
  adb shell am start -W -n "$pkg/.MainActivity"
  for i in {1..25}; do
    [[ "$(focus)" == *"$pkg/.MainActivity"* ]] && return
    sleep 1
  done
  echo 'Actual signed app did not launch'; return 1
}
adb install qualified/current/immutable/Minternet-Android.apk
test "$(version)" = "$BASELINE"
before=$(install_time);test -n "$before"
launch
adb shell "mkdir -p $(dirname "$marker"); printf '%s' minternet-retained-data > '$marker'"
adb shell am force-stop "$pkg"
# This pre-publication gate is a real same-signer in-place install, not a
# silent-updater simulation. Live no-tap qualification is a separate gate.
adb install -r release/android/Minternet-Android.apk
test "$(version)" = "$TARGET"
test "$(install_time)" = "$before"
test "$(adb shell cat "$marker")" = minternet-retained-data
launch
adb shell am force-stop "$pkg"
launch
test "$(adb shell cat "$marker")" = minternet-retained-data
test "$(version)" = "$TARGET"
test "$(install_time)" = "$before"
echo "PASS actual signed Android $BASELINE to $TARGET installed in place; package first-install time and app-owned persisted data retained across two launches"
