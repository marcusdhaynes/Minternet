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

# Emulate ordinarily dismissing the window, not force-stopping the app.
# After this setup there are no further inputs or scheduler commands.
dimensions=$(adb shell wm size | tail -1 | awk '{print $NF}')
width=${dimensions%x*}; height=${dimensions#*x}
[[ "$width" =~ ^[0-9]+$ && "$height" =~ ^[0-9]+$ ]]
adb shell input keyevent KEYCODE_APP_SWITCH
sleep 3
adb shell input swipe "$((width/2))" "$((height/2))" "$((width/2))" "$((height/9))" 400
for i in {1..20}; do
  if ! activities | grep -F 'ActivityRecord{' | grep -F "$pkg/.MainActivity" >/dev/null; then break; fi
  sleep 1
done
if activities | grep -F 'ActivityRecord{' | grep -F "$pkg/.MainActivity" >/dev/null; then
  echo 'Could not close browser normally; no silent-upgrade verdict.'; exit 1
fi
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
