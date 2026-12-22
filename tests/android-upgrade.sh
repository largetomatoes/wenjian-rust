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
pkg=com.wenjian.rust.mobile
screen(){
  for tick in {1..12}; do
    adb shell uiautomator dump /sdcard/qa.xml >/dev/null || true
    adb exec-out cat /sdcard/qa.xml > screen.xml || true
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
adb shell input swipe 550 1800 550 400 240
sleep 1
screen '进入问间'
python3 - <<'PY' | xargs adb shell input tap
import xml.etree.ElementTree as E, re
for n in E.parse('screen.xml').iter():
    if '进入问间' in [n.get('text'),n.get('content-desc')]:
        x,y,r,b=map(int,re.findall(r'\d+',n.get('bounds')))
        print((x+r)//2,(y+b)//2)
        break
else:
    raise RuntimeError('Missing onboarding action')
PY
sleep 2
screen '卡片集'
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
echo 'PASS installed 0.1, upgraded to 0.2 with old settings and resumed'
