#!/usr/bin/env bash
set -euo pipefail
pkg=app.minternet.browser
marker="/sdcard/Android/data/$pkg/files/rolling-update-marker"
meta(){ adb shell dumpsys package "$pkg"; }
version(){ meta | awk '/versionCode=/{split($0,a,"versionCode=");split(a[2],v," "); if(!x++)print v[1]}'; }
install_time(){ meta | awk '/firstInstallTime=/{if(!x++)print}'; }
activities(){ adb shell dumpsys activity activities; }
focus(){ activities | grep -E 'topResumedActivity|mResumedActivity' | head -n 1 || true; }
on_failure(){ adb logcat -d -s MinternetUpdater:I '*:S' || true; adb shell dumpsys jobscheduler "$pkg" || true; }
trap on_failure EXIT
adb logcat -c
adb install qualified/prior.apk
test "$(version)" = "$BASELINE"
adb shell appops set --uid "$pkg" REQUEST_INSTALL_PACKAGES allow
adb shell "mkdir -p $(dirname "$marker"); printf '%s' minternet-retained-data > '$marker'"
before=$(install_time)
test -n "$before"
adb shell am start -W -n "$pkg/.MainActivity"
for i in {1..20}; do
  current=$(focus)
  if [[ "$current" == *"$pkg/.MainActivity"* ]]; then break; fi
  sleep 1
done
[[ "$(focus)" == *"$pkg/.MainActivity"* ]]
# Verify the baseline remains installed while a browser window is open.
sleep 30
test "$(version)" = "$BASELINE"

# The first pass showed the scheduler defers with the browser open on both
# platforms. Empty the test window reliably without force-stopping Minternet:
# try Android Back, then use the emulator's "Don't keep activities" setting
# during Home only. Restore the setting before the actual no-input phase.
has_window(){ activities | grep -E 'Hist #[0-9]+: ActivityRecord' | grep -F "$pkg/.MainActivity" >/dev/null; }
adb shell input keyevent KEYCODE_BACK
sleep 4
if has_window; then
  keep=$(adb shell settings get global always_finish_activities)
  adb shell settings put global always_finish_activities 1
  # Bring back the existing task, then send it to the launcher.
  adb shell am start -W -n "$pkg/.MainActivity"
  adb shell am start -W -a android.intent.action.MAIN -c android.intent.category.HOME
  for i in {1..25}; do
    if ! has_window; then break; fi
    sleep 1
  done
  if [[ "$keep" == null || -z "$keep" ]]; then
    adb shell settings delete global always_finish_activities
  else
    adb shell settings put global always_finish_activities "$keep"
  fi
fi
if has_window; then
  activities | grep -F "$pkg/.MainActivity" || true
  echo 'Browser activity still exists; no silent-upgrade verdict.'; exit 1
fi
echo "No browser window remains. Android schedules the update; no more input."
for i in {1..100}; do
  cur=$(version)
  echo "poll=$i installed=$cur expected=$TARGET foreground=$(focus)"
  [[ "$(focus)" != *"$pkg/.MainActivity"* ]]
  [[ "$(focus)" != *[Pp]ackage[Ii]nstaller* ]]
  if [[ "$cur" == "$TARGET" ]]; then
    test "$(install_time)" = "$before"
    test "$(adb shell cat "$marker")" = minternet-retained-data
    echo "PASS: signed $BASELINE to $TARGET updated without interaction after window dismissal; data preserved."
    exit 0
  fi
  test "$cur" = "$BASELINE"
  sleep 15
done
echo 'Version did not advance during normal Android scheduling.'
exit 1
