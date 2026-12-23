#!/bin/bash
# Only on the hosted runner's ephemeral emulator, no connected personal devices.
set -euo pipefail
[[ "${GITHUB_ACTIONS:-}" == "true" ]]
export PATH="$ANDROID_HOME/cmdline-tools/latest/bin:$ANDROID_HOME/emulator:$ANDROID_HOME/platform-tools:$PATH"
image="system-images;android-35;google_apis;x86_64"
sdkmanager "$image" "emulator" </dev/null > "$RUNNER_TEMP/sdk.log" || { tail -c 700 "$RUNNER_TEMP/sdk.log"; exit 1; }
export ANDROID_USER_HOME="$RUNNER_TEMP/wj-android"
export ANDROID_AVD_HOME="$ANDROID_USER_HOME/avd"
mkdir -p "$ANDROID_AVD_HOME"
echo no | avdmanager create avd -n wj-ci -k "$image" -p "$ANDROID_AVD_HOME/wj-ci.avd" -d pixel_6
emulator -list-avds | grep -Fx wj-ci
emulator -avd wj-ci -port 5580 -no-snapshot -no-window -no-audio -no-boot-anim -gpu swiftshader_indirect -cores 2 >"$RUNNER_TEMP/emulator.log" 2>&1 &
emu=$!
export ANDROID_SERIAL=emulator-5580
trap 'adb emu kill || true; tail -8 "$RUNNER_TEMP/emulator.log"' EXIT
sleep 6; kill -0 "$emu"
timeout 90 adb wait-for-device
for tick in {1..100}; do if [[ "$(adb shell getprop sys.boot_completed | tr -d '\r')" == 1 ]]; then break; fi; sleep 2; done
adb shell getprop ro.product.cpu.abilist | grep arm64-v8a
adb shell input keyevent 82
# This emulator starts the system launcher and WebView together on cold boot.
# Let setup finish before opening the app and avoid unnecessary transitions.
adb shell settings put global window_animation_scale 0
adb shell settings put global transition_animation_scale 0
adb shell settings put global animator_duration_scale 0
sleep 12
pkg=com.wenjian.rust.mobile
screen(){
  for tick in {1..12}; do
    adb shell uiautomator dump /sdcard/qa.xml >/dev/null || true
    adb exec-out cat /sdcard/qa.xml > screen.xml || true
    if grep -q "Pixel Launcher isn" screen.xml; then
      # Dismiss only this named emulator launcher dialog. A Wenjian ANR is a failure.
      python3 tests/android-reader.py launcher
      continue
    fi
    if grep -q "$1" screen.xml; then return; fi
    if [[ "$tick" == 2 || "$tick" == 8 ]]; then
      echo "Checking screen: $1"
      grep -oE '(text|content-desc)="[^"]{1,60}"' screen.xml | tail -10 || true
    fi
    if [[ "$1" == "进入问间" ]]; then
      adb shell input swipe 550 1840 550 370 220
    fi
    sleep 1
  done
  adb logcat -d -b crash | tail -30
  grep -oE '(text|content-desc)="[^"]+"' screen.xml | cut -c1-105 | tail -22 || true
  adb logcat -d -s chromium | tail -12
  return 1
}
start(){
  adb shell am start -W -n "$pkg/.MainActivity"
  sleep 4
  adb shell pidof "$pkg"
}
adb install old.apk
start
screen '进入问间'
# The letter is a scrollable modal. Use the application's own back handler
# so this also covers narrow devices with the footer outside the viewport.
adb shell input keyevent KEYCODE_BACK
sleep 3
screen '卡片集'
python3 tests/android-reader.py seed || {
  adb logcat -d -b crash | tail -22
  adb logcat -d -s chromium | tail -15
  adb shell dumpsys window | grep -E 'mCurrentFocus|mFocusedApp' | head -4 || true
  # Gather new-version diagnostics even if the old UI is incompatible.
  # A broken seed still fails the job after both attempts.
  export WJ_SEED_FAILED=yes
}
adb shell am force-stop "$pkg"
adb install -r candidate.apk
adb shell dumpsys package "$pkg" | grep -F 'versionCode=57 '
start
screen '卡片集'
if grep -q '进入问间' screen.xml; then echo 'Lost prior settings'; exit 1; fi
adb shell input keyevent HOME
sleep 1
start
screen '卡片集'
python3 tests/android-reader.py upgraded
adb shell am force-stop "$pkg"
start
screen '卡片集'
python3 tests/android-reader.py reopen
if [[ "${WJ_SEED_FAILED:-no}" == yes ]]; then echo "Old version seed failed";exit 1;fi
echo 'PASS installed 0.1, upgraded to 0.2 with old settings and resumed'
