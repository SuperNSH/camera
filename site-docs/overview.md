---
title: Overview & Installation
summary: A camera API for Native Shell apps in Rust and TSX. Real capture works on macOS, iOS, Android, Windows and Linux, and on the web in TSX; the Rust API on wasm32 is not wired yet.
---

## What it is

`nsh-camera` gives Native Shell apps one API for listing cameras, taking photos, recording video and reading preview frames, in Rust and TSX. It is a supernsh library.

**Real capture is new.** macOS and iOS use AVFoundation, Windows uses Media Foundation, Linux uses GStreamer, and the web uses browser camera APIs through `webBackend()` in TSX. The native backends build and pass tests in CI; the web backend has not run in CI yet. None has been tried on a real device. The Rust API on wasm32 fails with `ERR_CAMERA_NOT_AVAILABLE`. Two test backends, `FakeBackend` in Rust and `memoryBackend()` in TSX, run camera screens without a camera.

## Installation

In your app's directory:

```bash
nsh add nsh-camera
```

For a Rust app:

```bash
cargo add nsh-camera
```

The required NSH release is listed in [`nsh.json`](https://github.com/SuperNSH/camera/blob/master/nsh.json).

## Quick start

Both samples script a camera, then take a photo from it. A scripted photo has no image data.

```tsx
import { Camera } from "nsh-camera";
import { memoryBackend } from "nsh-camera/memory";

export async function takePhoto() {
  const camera = new Camera({
    backend: memoryBackend({ devices: [{ id: "back", name: "Back camera", position: "back" }] }),
  });
  await camera.requestPermission();
  const device = await camera.open("back");
  const photo = await device.capturePhoto({ resolution: { width: 1280, height: 720 } });
  await device.close();
  return photo;
}
```
```rust
use std::sync::Arc;

use nsh_camera::{
    Camera, CameraError, CameraId, CameraInfo, CameraPosition, FakeBackend, Photo, PhotoOptions,
};

pub fn take_photo() -> Result<Photo, CameraError> {
    let backend = Arc::new(FakeBackend::new());
    backend.with_devices(vec![CameraInfo {
        id: CameraId("back".to_owned()),
        name: "Back camera".to_owned(),
        position: CameraPosition::Back,
    }]);
    let camera = Camera::with_backend(backend);
    camera.request_permission()?;
    let device = camera.open(&CameraId("back".to_owned()))?;
    let photo = device.capture_photo(&PhotoOptions::default())?;
    device.close()?;
    Ok(photo)
}
```

## Platform support

| Platform | Backend | Today |
|---|---|---|
| macOS, iOS | AVFoundation | Builds and passes tests in CI. Not yet tried on a real device |
| Android 8.0 and later | Camera2 | Builds and passes tests in CI. Not yet tried on a real device |
| Windows | Media Foundation | Builds and passes tests in CI. Not yet tried on a real device |
| Linux | GStreamer | Passes capture tests in CI on virtual cameras. Not yet tried on a real device |
| Web | getUserMedia, canvas/ImageCapture, MediaRecorder | TSX only (`webBackend()`); unverified: its mocked and Chromium fake-camera tests have not run in CI yet, and no real camera has been tried. Rust answers `ERR_CAMERA_NOT_AVAILABLE` |

`memoryBackend()` is plain TypeScript and `FakeBackend` is plain Rust, so both run without a camera.

## Limits

- `new Camera()` in TSX has no backend and only returns `ERR_CAMERA_NOT_AVAILABLE`. Pass `rustBackend()` from `nsh-camera/rust` to reach the native platform camera, or `webBackend()` from `nsh-camera` or `nsh-camera/web` on the web.
- On the web `permission()` reads the Permissions API, `devices()` hides entries without an id until permission is granted, and photos are JPEG, PNG or WebP only. Recordings report the MIME type the browser's `MediaRecorder` produced: MP4 where supported, else WebM. Orientation locking and background capture work only as far as the browser allows.
- `Camera::new()` in Rust uses the platform camera. Its calls can block, so run them off the UI thread.
- On Windows there is no permission prompt: the privacy switches in Settings decide. HEIF needs codecs from the Microsoft Store, a camera always reports `landscape-left`, and Windows N editions need the Media Feature Pack.
- On Android the app must be in the foreground. In the background a running recording is discarded and `stop` returns `ERR_CAMERA_INTERRUPTED`.
- There is no preview view. Preview is a stream you read one frame at a time, as tightly packed RGBA8.
- Recordings are returned as bytes in memory, not as files.

## Next

- [Capture workflow](/camera/latest/docs/guides/capture/)
- [Testing with scripted cameras](/camera/latest/docs/guides/testing/)
- [API reference](/camera/latest/docs/api/rust-and-tsx/)
