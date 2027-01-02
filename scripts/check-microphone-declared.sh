#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
root=$PWD
target=$1
work=$(mktemp -d)
trap 'rm -rf "$work" "$root/examples/demo/.nsh"' EXIT
failed=0

case $target in
  macos)
    camera=(NSCameraUsageDescription com.apple.security.device.camera)
    microphone=(NSMicrophoneUsageDescription com.apple.security.device.audio-input)
    extra=(--sign -)
    ;;
  ios-simulator)
    camera=(NSCameraUsageDescription)
    microphone=(NSMicrophoneUsageDescription)
    extra=()
    ;;
  android)
    camera=(android.permission.CAMERA)
    microphone=(android.permission.RECORD_AUDIO)
    extra=(--abi "${ABI:-x86_64}")
    ;;
  *)
    echo "usage: check-microphone-declared.sh macos | ios-simulator | android" >&2
    exit 2
    ;;
esac

mkdir -p "$work/silent/src"
cd "$work/silent"
cat > nsh.json <<'JSON'
{ "name": "Silent camera", "id": "dev.supernsh.camera.silent", "rust": ".", "root": "App" }
JSON
cat > Cargo.toml <<TOML
[package]
name = "silent-camera"
version = "0.1.0"
edition = "2024"
publish = false

[workspace]

[dependencies]
nsh-base = "0.12.0"
nsh-core = "0.12.0"
nsh-camera = { path = "$root", default-features = false }
TOML
cat > src/lib.rs <<'RUST'
use nsh_core::prelude::*;

#[native_module("silent-camera/native")]
fn native(registry: &mut Registry) {
    registry.register::<App>();
}

#[component]
pub fn App() -> impl IntoElement {
    let _camera = nsh_camera::Camera::new();
    view().child(text("silent camera"))
}
RUST
nsh package --target "$target" ${extra[@]+"${extra[@]}"} --app-version 0.1.0 --build 1 --out "$work/silent/out"

cd "$root/examples/demo"
nsh package App.tsx --target "$target" ${extra[@]+"${extra[@]}"} --app-version 0.1.0 --build 1 --out "$work/demo/out"
cd "$root"

declarations() {
  local out="$work/$1/out"
  if [ "$target" = android ]; then
    local tools
    tools=$(ls -d "$ANDROID_HOME"/build-tools/* | sort -V | tail -1)
    "$tools/aapt2" dump permissions "$out"/*.apk
    return
  fi
  local bundle
  bundle=$(ls -d "$out"/*.app)
  if [ "$target" = macos ]; then
    plutil -p "$bundle/Contents/Info.plist"
    codesign -d --entitlements - --xml "$bundle" 2>/dev/null
  else
    plutil -p "$bundle/Info.plist"
  fi
}

expect() {
  local app=$1 wanted=$2 key found
  shift 2
  for key in "$@"; do
    found=no
    if grep -qF "$key" "$work/$app.declared"; then found=yes; fi
    echo "$app: $key declared: $found"
    if [ "$found" != "$wanted" ]; then
      echo "$app: $key declared should be $wanted" >&2
      failed=1
    fi
  done
}

declarations silent > "$work/silent.declared"
declarations demo > "$work/demo.declared"
expect silent yes "${camera[@]}"
expect silent no "${microphone[@]}"
expect demo yes "${camera[@]}" "${microphone[@]}"
exit "$failed"
