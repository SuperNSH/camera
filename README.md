# nsh-camera

Photo capture, video recording and live preview for [Native Shell](https://nsh.dev) apps in Rust and TSX. The API mirrors the shape of [Flutter's camera plugins](https://pub.dev/packages/camera), [react-native-vision-camera](https://github.com/mrousavy/react-native-vision-camera) and the browser's `getUserMedia`.

What it does:

- Lists cameras, opens one, and captures a photo with a chosen resolution and MIME type.
- Records video to bytes in memory, one recording per device, resolved exactly once by `stop()` or `cancel()`.
- Streams preview frames one at a time through `next_frame()`.
- Reports permissions and failures with stable codes such as `ERR_CAMERA_PERMISSION_DENIED` or `ERR_CAMERA_ALREADY_RESOLVED`.
- Exposes `#[native_module("nsh-camera/native")]` with `rustBackend()`, and a `memoryBackend()` for tests and demos.

macOS and iOS capture through AVFoundation, Android through Camera2 and MediaRecorder, Windows through Media Foundation, and the web through browser APIs in TSX (`webBackend()`). The Rust camera API still has no backend on wasm32. `docs/parity.md` lists every reference API and its status; `docs/decisions.md` records why each choice was made.

## Install

In the app's directory:

```sh
nsh add nsh-camera
```

Needs NSH 0.11.1 or later.

The TSX imports are `nsh-camera`, `nsh-camera/rust`, `nsh-camera/memory` and `nsh-camera/web`.

## Try the demo

The demo in `examples/demo` captures a photo, reads a preview frame and records. It starts on the simulated memory backend and can switch to the platform's real camera. Open it on the web at https://supernsh.github.io/camera/, or download a build of the latest `master`:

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
nsh-camera = "0.6"
```

```rust
use nsh_camera::{Camera, CameraError, ErrorKind, PhotoOptions};

fn capture(camera: &Camera) -> Result<Vec<u8>, CameraError> {
    camera.request_permission()?;
    let devices = camera.devices()?;
    let first = devices
        .first()
        .ok_or_else(|| CameraError::new(ErrorKind::NotAvailable))?;
    let device = camera.open(&first.id)?;
    let photo = device.capture_photo(&PhotoOptions::default())?;
    Ok(photo.data)
}
```

`Camera::new()` uses the platform's backend from `src/platform/`. Its calls can block, so run them off the UI thread. The `FakeBackend` in `nsh_camera` scripts a camera for tests, and `examples/rust-app` is a complete app with a headless test.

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

Use `rustBackend()` from `nsh-camera/rust` to reach the platform camera through the crate's native module. On the web use `webBackend()` from `nsh-camera` or `nsh-camera/web`; `rustBackend()` there answers `ERR_CAMERA_NOT_AVAILABLE`. `new Camera()` stays unwired on every platform.

`examples/demo` is the demo app, `examples/tsx-app` holds the TSX example and `nsh test` suite, and `examples/rust-app` holds the Rust example and headless test.

## Platform support

| Platform | Backend | Status |
|---|---|---|
| macOS and iOS | AVFoundation | Builds and passes tests in CI. Not yet tried on a real device |
| Android 8.0 and later | Camera2 and MediaRecorder | Builds and passes tests in CI, on API 30 and 34 emulators. Not yet tried on a real device. |
| Windows | Media Foundation | Builds and passes tests in CI. Not yet tried on a real device |
| Linux | GStreamer | Passes capture tests in CI on virtual cameras. Not yet tried on a real device |
| Web | getUserMedia, canvas/ImageCapture, MediaRecorder (TSX only) | Unverified: the CI jobs for the mocked tests and the Chromium fake-camera test have not run yet. Not tried with a real camera. The Rust API has no web backend |

A platform without a backend answers `ERR_CAMERA_NOT_AVAILABLE`.

On macOS and iOS the crate adds the usage descriptions and the macOS entitlements to your app. Photos are JPEG, or HEIF where the camera offers it, and recordings are H.264 MP4. iOS output follows the way the device is held. A Mac camera does not turn: it reports `landscape-left` and accepts no other locked orientation. The iOS simulator has no camera.

### Android

- The crate adds the camera and microphone permissions; no Gradle edits. Building needs the Android SDK and JDK that NSH already requires.
- `request_permission()` waits for the answer on a worker thread. On the main thread it returns `NotDetermined` at once. The first recording with audio asks for the microphone the same way.
- Photos are JPEG, or HEIF on Android 10 where the camera offers it. Recordings are H.264 MP4, with AAC when audio is on.
- Photos and frames follow the display rotation. A recording keeps the orientation it started with.
- In the background the camera is released and a running recording ends with `ERR_CAMERA_INTERRUPTED`. The device and preview work again when the app returns.

### Windows

- Windows has no permission prompt for desktop apps, so `requestPermission()` answers at once. With "Camera access" or "Let desktop apps access your camera" off in Settings, `permission()` reports `Denied` and `requestPermission()` fails with `ERR_CAMERA_PERMISSION_PERMANENTLY_DENIED`. When an administrator turns the camera off for the machine, it fails with `ERR_CAMERA_PERMISSION_RESTRICTED`.
- An MSIX package also has its own switch. `permission()` does not read it. When Windows refuses the camera for that reason, `open()` fails with `ERR_CAMERA_PERMISSION_DENIED`.
- Without a size or frame rate, the camera runs at up to 1920×1080.
- Photos are JPEG. HEIF works only with the [HEIF and HEVC codecs](https://learn.microsoft.com/en-us/windows/win32/wic/heif-codec) from the Microsoft Store, and fails with `ERR_CAMERA_FORMAT_UNSUPPORTED` without them.
- Recordings are H.264 MP4, with AAC from the default microphone when audio is on.
- A camera reports `landscape-left`, and no other orientation can be locked. Turning a tablet is not followed.
- Windows N editions need the [Media Feature Pack](https://support.microsoft.com/en-us/topic/media-feature-pack-list-for-windows-n-editions-c1c6fffa-d052-8338-7a79-a4bb980a700a). Without it an app that uses this crate may not start.

### Web

- The web backend is TSX only: `webBackend()` from `nsh-camera` or `nsh-camera/web`. `rustBackend()` and the Rust crate on wasm32 keep returning `ERR_CAMERA_NOT_AVAILABLE`.
- `permission()` reads `navigator.permissions.query({name: "camera"})` and falls back to `not-determined` where the query is missing or refuses. `requestPermission()` prompts with `getUserMedia({video: true})`; a refusal is `ERR_CAMERA_PERMISSION_DENIED`, and a `denied` query before asking is `ERR_CAMERA_PERMISSION_PERMANENTLY_DENIED`.
- `devices()` lists video inputs from `enumerateDevices()`. Blank labels get a generic name; positions come from the label and are updated from the track's `facingMode` once a camera is open. Entries without an id, as before permission is granted, are left out.
- It needs a secure context (HTTPS or localhost) and a page allowed to use the camera; inside an iframe add `allow="camera"`.
- `open()` asks for `deviceId: {exact: id}` on a hidden `<video playsinline muted>`. A removed device is `ERR_CAMERA_NOT_AVAILABLE`, a busy camera `ERR_CAMERA_DEVICE_BUSY`, an unknown id `ERR_CAMERA_NOT_AVAILABLE`, and a failed video start `ERR_CAMERA_BACKEND`.
- Photos are JPEG by default or when asked, plus PNG and WebP; HEIF and other types resolve `ERR_CAMERA_FORMAT_UNSUPPORTED`. JPEG photos without a requested resolution use `ImageCapture.takePhoto()` where the browser has it and otherwise draw the video onto a canvas. A requested resolution sets exact track constraints and encodes the canvas at that size. Without an exact resolution or a decodable still, the reported size is the track's settings.
- Preview frames are tightly packed RGBA8 from a canvas drawing the hidden video, at the track's settings size. `nextFrame()` waits for a frame callback where available, then falls back to the current frame.
- Recordings are `MediaRecorder` output. An explicit `mime` must be supported or the call resolves `ERR_CAMERA_FORMAT_UNSUPPORTED`; without one, MP4 is preferred where the browser records it, else WebM. `Recording.mime` is what the recorder reported. `audio: true` asks for the microphone in a second `getUserMedia` call; a refusal resolves `ERR_CAMERA_MIC_PERMISSION_DENIED`.
- `resolution` and `fps` are applied as exact track constraints and checked against `getSettings()`; a mismatch resolves `ERR_CAMERA_FORMAT_UNSUPPORTED`. While a recording runs, a photo at another resolution is refused.
- `orientation` locking uses `screen.orientation.lock()` where it exists; where it is missing or refuses, the recording resolves `ERR_CAMERA_ORIENTATION_UNSUPPORTED`. `session.orientation()` reads `screen.orientation` and falls back to `portrait-up`.
- A muted track makes later calls and a running recording resolve `ERR_CAMERA_INTERRUPTED` until it unmutes; an ended track makes later calls `ERR_CAMERA_NOT_AVAILABLE` and a running recording `ERR_CAMERA_INTERRUPTED`. The web cannot capture from a background tab.

## Layout

- `src/`: the Rust crate and native module — API in `lib.rs`, `options.rs`, `error.rs`, `backend.rs`, `camera.rs`, `device.rs`, `fake.rs`, `native.rs`, and platform backends under `src/platform/`.
- `tsx/`: the TypeScript module (`index.ts`, `camera.ts`, `device.ts`, `backend.ts`, `errors.ts`, `options.ts`, `rust.ts`, `memory.ts`, `web.ts`).
- `tests/`: Rust integration tests.
- `examples/demo/`: NSH demo app packaged for all nine targets.
- `examples/tsx-app/`: TSX example and `nsh test` suite, including mocked web-backend tests.
- `examples/web-app/`: browser check driven by `nsh test --target web` against a fake camera.
- `examples/rust-app/`: Rust example and `nsh_testing::Headless` test.
- `android/`, `build.rs`: the Java half of the Android backend. `examples/android-camera/` is its emulator check.
- `docs/`: `brief.md`, `goals.md`, `decisions.md`, `parity.md`.

## What CI does, and what it does not

CI runs on every push to `master` and on pull requests:

- **Format**: `cargo fmt --all -- --check` for the root crate and `examples/rust-app`.
- **Rust** on Linux, macOS and Windows: Clippy with `-D warnings` over all targets and the test suite for `nsh-camera` and `examples/rust-app`. The macOS job also runs Clippy for iOS and the iOS simulator.
- **Windows virtual camera** on Windows 11 arm64: `tests/windows-camera` registers a virtual camera and runs listing, photos, preview, recording, the privacy switch and unplugging through the real backend. The `windows-latest` runner is Windows Server, which refuses to start a virtual camera.
- **Package**: `scripts/publish-crates.sh verify` and `scripts/check-nsh-add.sh`, which installs the packaged `.crate` into a fresh TSX app with `nsh add --path` and checks the exports.
- **Cross-check** for Android and wasm: Clippy for each target, which compiles each platform's seam.
- **Android emulator**, API 30 and 34: permissions, photos, preview, recording, rotation and backgrounding against the emulated camera.
- **TypeScript**: `nsh check`, `nsh build` with no warnings, and `nsh test` in `examples/tsx-app` (including the mocked `web.test.tsx`), plus `nsh check` in `examples/demo`.
- **Web camera**, on Ubuntu: `nsh check` in `examples/web-app`, then `nsh test --target web` in it against headless Chrome with `--use-fake-device-for-media-stream --use-fake-ui-for-media-stream`, covering permissions, listing, photos, a preview frame, video and audio recordings, cancel and close.
- **Demo**, on `master` only (or manual dispatch with `demo: true`): NSH 0.11.1 packages `examples/demo` for macOS, Linux and Windows (x86_64 and arm64), the iOS simulator, Android and web, and the `latest` release is replaced with those nine builds. The Apple builds are added once GitHub has a free Mac; until then the release keeps the previous ones.
- **Pages**, on `master` only: the demo's web build is deployed to GitHub Pages at https://supernsh.github.io/camera/.

No real camera has been opened in CI: the runners have none. CI drives the Android emulator's camera and, on Windows, a virtual camera, uses Chrome's fake media devices on the web, and encodes made-up frames and sound. Recording from a microphone on Windows has not run, because the runner has none. On macOS, CI lists cameras, reads the permission and writes an MP4 from made-up frames and sound. Real capture, permission prompts, rotation and interruptions have not been tried on a device. `docs/parity.md` tracks the evidence.

## Development

Nothing builds on a developer's machine. Compile, test and package in CI, and read the results with `gh run`. `cargo fmt` is the only local command the repo expects.

## License

MIT, as in [LICENSE](LICENSE).
