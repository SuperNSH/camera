# nsh-camera

Photo capture, video recording and live preview for [Native Shell](https://nsh.dev) apps in Rust and TSX. The API mirrors the shape of [Flutter's camera plugins](https://pub.dev/packages/camera), [react-native-vision-camera](https://github.com/mrousavy/react-native-vision-camera) and the browser's `getUserMedia`.

What it does:

- Lists cameras, opens one, and captures a photo with a chosen resolution and MIME type.
- Records video to bytes in memory, one recording per device, resolved exactly once by `stop()` or `cancel()`.
- Streams preview frames one at a time through `next_frame()`.
- Reports permissions and failures with stable codes such as `ERR_CAMERA_PERMISSION_DENIED` or `ERR_CAMERA_ALREADY_RESOLVED`.
- Exposes `#[native_module("nsh-camera/native")]` with `rustBackend()`, and a `memoryBackend()` for tests and demos.

No native capture backend is wired in this release. Every platform seam resolves `ERR_CAMERA_NOT_AVAILABLE`, so the API, the error contract and the fake and memory backends are what the crate ships. `docs/parity.md` lists every reference API and its status; `docs/decisions.md` records why each choice was made.

## Install

In the app's directory:

```sh
nsh add nsh-camera
```

Needs NSH 0.11.1 or later.

The TSX imports are `nsh-camera`, `nsh-camera/rust` and `nsh-camera/memory`.

## Try the demo

The demo in `examples/demo` drives the camera API through the memory backend: capture a photo, start a recording and stop it. It also asks the native backend for permission and shows the coded answer, which is `ERR_CAMERA_NOT_AVAILABLE` until a platform seam is wired. Open it on the web at https://supernsh.github.io/camera/, or download a build of the latest `master`:

| Platform | Download |
|---|---|
| macOS (Apple silicon) | [camera-demo-macos-arm64.zip](https://github.com/SuperNSH/camera/releases/latest/download/camera-demo-macos-arm64.zip) |
| macOS (Intel) | [camera-demo-macos-x86_64.zip](https://github.com/SuperNSH/camera/releases/latest/download/camera-demo-macos-x86_64.zip) |
| Linux x86_64 | [camera-demo-linux-x86_64.tar.gz](https://github.com/SuperNSH/camera/releases/latest/download/camera-demo-linux-x86_64.tar.gz) |
| Linux arm64 | [camera-demo-linux-arm64.tar.gz](https://github.com/SuperNSH/camera/releases/latest/download/camera-demo-linux-arm64.tar.gz) |
| Windows x86_64 | [camera-demo-windows-x86_64.zip](https://github.com/SuperNSH/camera/releases/latest/download/camera-demo-windows-x86_64.zip) |
| Windows arm64 | [camera-demo-windows-arm64.zip](https://github.com/SuperNSH/camera/releases/latest/download/camera-demo-windows-arm64.zip) |
| iOS simulator | [camera-demo-ios-simulator.zip](https://github.com/SuperNSH/camera/releases/latest/download/camera-demo-ios-simulator.zip) |
| Android (arm64) | [camera-demo-android.apk](https://github.com/SuperNSH/camera/releases/latest/download/camera-demo-android.apk) |
| Web (static site) | [camera-demo-web.tar.gz](https://github.com/SuperNSH/camera/releases/latest/download/camera-demo-web.tar.gz) |

The macOS builds are ad hoc signed, not notarized. Clear the quarantine flag before opening one: `xattr -dr com.apple.quarantine <the unzipped .app>`. The iOS build is an arm64 simulator build; install it with `xcrun simctl install booted <the unzipped .app>`.

## Install and use it in Rust

Add the crate to `Cargo.toml`:

```toml
[dependencies]
nsh-camera = "0.5"
```

```rust
use nsh_camera::{Camera, CameraId, PhotoOptions};

fn capture(camera: &Camera) -> Result<Vec<u8>, nsh_camera::CameraError> {
    let device = camera.open(&CameraId("back".to_owned()))?;
    let photo = device.capture_photo(&PhotoOptions::default())?;
    Ok(photo.data)
}
```

`Camera::new()` uses the default backend, which is not wired yet; the platform seams are in `src/platform/`. The `FakeBackend` in `nsh_camera` scripts a camera for tests, and `examples/rust-app` is a complete app with a headless test.

## Install and use it in TSX

After `nsh add nsh-camera`, import the package. From a local checkout instead, add a path dependency in the app's `nsh.json`:

```json
{
  "dependencies": {
    "nsh-camera": { "path": "path/to/camera" }
  }
}
```

```tsx
import { Camera } from "nsh-camera";
import { memoryBackend } from "nsh-camera/memory";

const camera = new Camera({
  backend: memoryBackend({ devices: [{ id: "back", name: "Back camera", position: "back" }] }),
});
const device = await camera.open("back");
const photo = await device.capturePhoto({ resolution: { width: 1280, height: 720 } });
```

Use `rustBackend()` from `nsh-camera/rust` to reach the crate through its native module; in this release every call there resolves `ERR_CAMERA_NOT_AVAILABLE`.

`examples/demo` is the demo app, `examples/tsx-app` holds the TSX example and `nsh test` suite, and `examples/rust-app` holds the Rust example and headless test.

## Platform support

| Platform | Backend | Status |
|---|---|---|
| macOS and iOS | AVFoundation seam | Unwired; resolves `ERR_CAMERA_NOT_AVAILABLE` |
| Android | CameraX seam | Unwired; resolves `ERR_CAMERA_NOT_AVAILABLE` |
| Windows and Linux | nokhwa seam | Unwired; resolves `ERR_CAMERA_NOT_AVAILABLE` |
| Web | none | Out of scope |

The seams compile for every target, so the API and the error contract are checked everywhere. Real capture is not.

## Layout

- `src/`: the Rust crate and native module — API in `lib.rs`, `options.rs`, `error.rs`, `backend.rs`, `camera.rs`, `device.rs`, `fake.rs`, `native.rs`, and platform seams under `src/platform/`.
- `tsx/`: the TypeScript module (`index.ts`, `camera.ts`, `device.ts`, `backend.ts`, `errors.ts`, `options.ts`, `rust.ts`, `memory.ts`).
- `tests/`: Rust integration tests.
- `examples/demo/`: NSH demo app packaged for all nine targets.
- `examples/tsx-app/`: TSX example and `nsh test` suite.
- `examples/rust-app/`: Rust example and `nsh_testing::Headless` test.
- `docs/`: `brief.md`, `goals.md`, `decisions.md`, `parity.md`.

## What CI does, and what it does not

CI runs on every push to `master` and on pull requests:

- **Format**: `cargo fmt --all -- --check` for the root crate and `examples/rust-app`.
- **Rust** on Linux, macOS and Windows: Clippy with `-D warnings` over all targets and the test suite for `nsh-camera` and `examples/rust-app`. The macOS job also runs Clippy for iOS and the iOS simulator.
- **Package**: `scripts/publish-crates.sh verify` and `scripts/check-nsh-add.sh`, which installs the packaged `.crate` into a fresh TSX app with `nsh add --path` and checks the exports.
- **Cross-check** for Android and wasm: Clippy for each target, which compiles each platform's seam.
- **TypeScript**: `nsh check`, `nsh build` with no warnings, and `nsh test` in `examples/tsx-app`, plus `nsh check` in `examples/demo`.
- **Demo**, on `master` only (or manual dispatch with `demo: true`): NSH 0.11.1 packages `examples/demo` for macOS, Linux and Windows (x86_64 and arm64), the iOS simulator, Android and web, and the `latest` release is replaced with those nine builds. The Apple builds are added once GitHub has a free Mac; until then the release keeps the previous ones.
- **Pages**, on `master` only: the demo's web build is deployed to GitHub Pages at https://supernsh.github.io/camera/.

No camera has been opened in CI. Real capture, permission prompts and interruptions stay unverified until a native backend is wired. `docs/parity.md` tracks the evidence.

## Development

Nothing builds on a developer's machine. Compile, test and package in CI, and read the results with `gh run`. `cargo fmt` is the only local command the repo expects.

## License

MIT, as in [LICENSE](LICENSE).
