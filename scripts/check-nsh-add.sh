#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."

version=$(cargo metadata --no-deps --format-version 1 | jq -er '.packages[] | select(.name == "nsh-camera") | .version')
package=$PWD/target/package/nsh-camera-$version
if [ ! -d "$package" ]; then
  [ -f "$package.crate" ] || { echo "missing $package.crate; run scripts/publish-crates.sh verify first" >&2; exit 1; }
  tar xzf "$package.crate" -C target/package
fi

app=$(mktemp -d)
trap 'rm -rf "$app"' EXIT
cd "$app"
echo '{ "name": "consumer", "id": "dev.supernsh.consumer", "entry": "App.tsx" }' > nsh.json
cat > App.tsx <<'TSX'
import { mount, Text } from "nsh";
import { Camera, webBackend } from "nsh-camera";
import { memoryBackend } from "nsh-camera/memory";
import { rustBackend } from "nsh-camera/rust";
import { webBackend as webOnly } from "nsh-camera/web";

const camera = new Camera({ backend: memoryBackend() });
const label = `${typeof camera.open}:${typeof rustBackend}:${typeof webBackend}:${typeof webOnly}`;

mount(() => <Text>{label}</Text>);
TSX
nsh init .
nsh add --path "$package"
nsh check
grep -q 'open(id: string): Promise<number>' .nsh/types/nsh-camera/native.d.ts
grep -q 'capturePhoto(device: number, options?: NativePhotoOptions | null): Promise<NativePhoto>' .nsh/types/nsh-camera/native.d.ts
nsh build
sed -i.bak 's/rustBackend/rustBackendd/g' App.tsx
if nsh check > check.log 2>&1; then echo "nsh check accepted a misspelled import" >&2; exit 1; fi
grep -q "rustBackendd" check.log
