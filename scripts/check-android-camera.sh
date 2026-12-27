#!/usr/bin/env bash
set -euo pipefail

apk=$1
out=$2
package=dev.supernsh.camera.check
activity=$package/com.longbridge.nsh.AppActivity
mkdir -p "$out"

tap_deny() {
  for _ in $(seq 1 30); do
    adb shell uiautomator dump /sdcard/ui.xml > /dev/null 2>&1 || true
    bounds=$(adb shell cat /sdcard/ui.xml 2> /dev/null \
      | grep -oE '<node [^>]*>' \
      | grep -E 'resource-id="[^"]*:id/permission_deny(_and_dont_ask_again)?_button"' \
      | grep -oE 'bounds="\[[0-9]+,[0-9]+\]\[[0-9]+,[0-9]+\]"' \
      | head -n 1 || true)
    if [ -n "$bounds" ]; then
      read -r left top right bottom <<< "$(grep -oE '[0-9]+' <<< "$bounds" | tr '\n' ' ')"
      adb shell input tap $(((left + right) / 2)) $(((top + bottom) / 2))
      return
    fi
    sleep 1
  done
  echo "no permission dialog appeared" >&2
  adb shell cat /sdcard/ui.xml >&2 || true
  return 1
}

answer() {
  case "$1" in
    deny) tap_deny ;;
    grant-camera) adb shell pm grant $package android.permission.CAMERA ;;
    grant-microphone) adb shell pm grant $package android.permission.RECORD_AUDIO ;;
    rotate)
      adb shell settings put system accelerometer_rotation 0
      adb shell settings put system user_rotation 1
      ;;
    unrotate) adb shell settings put system user_rotation 0 ;;
    home) adb shell input keyevent KEYCODE_HOME ;;
    front) adb shell am start -n $activity > /dev/null ;;
    *)
      echo "unknown request: $1" >&2
      return 1
      ;;
  esac
}

logcat_pid=
finish() {
  if [ -n "$logcat_pid" ]; then kill "$logcat_pid" 2> /dev/null || true; fi
  adb logcat -d > "$out/logcat.txt" || true
}
trap finish EXIT

adb root
adb wait-for-device
adb shell settings put system accelerometer_rotation 0
adb shell settings put system user_rotation 0
adb install -r "$apk"
adb logcat -c
adb shell am start -n $activity

verdict=
exec 3< <(exec adb logcat -v raw -s nsh nsh-camera AndroidRuntime DEBUG)
logcat_pid=$!
while IFS= read -r -t 240 -u 3 line; do
  echo "$line"
  case "$line" in
    *"CHECK ASK "*) answer "${line##*CHECK ASK }" < /dev/null ;;
    *"CHECK DONE"*)
      verdict=done
      break
      ;;
    *"CHECK FAIL"* | *"FATAL EXCEPTION"* | *"Fatal signal"*) break ;;
  esac
done
if [ "$verdict" != done ]; then
  sleep 2
  adb logcat -d | tail -n 300 >&2
  echo "the camera check did not finish" >&2
  exit 1
fi

for file in photo-back.jpg photo-front.jpg photo-turned.jpg frame.rgba frame.size clip.mp4 short.mp4; do
  adb exec-out cat "/data/data/$package/files/$file" > "$out/$file"
  test -s "$out/$file"
done

decodes() {
  errors=$(ffprobe -v error -count_frames -show_entries stream=nb_read_frames -of default=nw=1:nk=1 "$1" 2>&1 > "$out/counted")
  if [ -n "$errors" ] || [ ! -s "$out/counted" ] || grep -qvxE '[1-9][0-9]*' "$out/counted"; then
    echo "$1 does not decode cleanly: $errors $(cat "$out/counted")" >&2
    return 1
  fi
  rm "$out/counted"
}

codecs() {
  ffprobe -v error -show_entries stream=codec_name -of default=nw=1:nk=1 "$1" | sort | paste -sd, -
}

for photo in "$out"/photo-*.jpg; do
  test "$(codecs "$photo")" = mjpeg
  decodes "$photo"
done
test "$(codecs "$out/clip.mp4")" = aac,h264
test "$(codecs "$out/short.mp4")" = h264
decodes "$out/clip.mp4"
decodes "$out/short.mp4"
seconds=$(ffprobe -v error -show_entries format=duration -of default=nw=1:nk=1 "$out/clip.mp4")
echo "clip lasts ${seconds}s"
awk -v seconds="$seconds" 'BEGIN { exit !(seconds >= 2 && seconds <= 15) }'
frames=$(ffprobe -v error -count_frames -select_streams v -show_entries stream=nb_read_frames -of default=nw=1:nk=1 "$out/clip.mp4")
echo "clip has $frames video frames"
test "$frames" -ge 10
ffmpeg -v error -f rawvideo -pix_fmt rgba -s "$(cat "$out/frame.size")" -i "$out/frame.rgba" -frames:v 1 "$out/frame.png"
rm "$out/frame.rgba" "$out/frame.size"
