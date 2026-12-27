---
title: Overview & Installation
summary: A camera API for Native Shell apps in Rust and TSX. No native capture backend is wired yet.
---

## What it is

`nsh-camera` gives Native Shell apps one API for listing cameras, taking photos, recording video and reading preview frames, in Rust and TSX. It is a supernsh library.

**It cannot open a real camera yet.** Every platform backend is an empty seam, so real calls fail with `ERR_CAMERA_NOT_AVAILABLE`. What works today is the API, the error codes, and the two test backends: `FakeBackend` in Rust and `memoryBackend()` in TSX. Use it to build and test your camera screens before capture lands.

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

| Platform | Planned backend | Today |
|---|---|---|
| macOS, iOS | AVFoundation | Not wired: `ERR_CAMERA_NOT_AVAILABLE` |
| Android | CameraX | Not wired: `ERR_CAMERA_NOT_AVAILABLE` |
| Windows, Linux | nokhwa | Not wired: `ERR_CAMERA_NOT_AVAILABLE` |
| Web | none | Out of scope |

`memoryBackend()` is plain TypeScript and `FakeBackend` is plain Rust, so both run without a camera.

## Limits

- `new Camera()` in TSX and `Camera::new()` in Rust use a backend that only returns `ERR_CAMERA_NOT_AVAILABLE`.
- `rustBackend()` from `nsh-camera/rust` reaches the Rust crate, so it fails the same way.
- There is no preview view. Preview is a stream you read one frame at a time.
- Recordings are returned as bytes in memory, not as files.

## Next

- [Capture workflow](/camera/latest/docs/guides/capture/)
- [Testing with scripted cameras](/camera/latest/docs/guides/testing/)
- [API reference](/camera/latest/docs/api/rust-and-tsx/)
