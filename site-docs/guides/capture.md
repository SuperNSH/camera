---
title: Capture Workflow
summary: Permissions, devices, photos, recording and preview, with the errors each step can return.
---

## The order of calls

Ask for permission, list devices, open one by id, then capture. Close the device when you are done.

```tsx
import { Camera, type CameraBackend } from "nsh-camera";

export async function photoFromFirstCamera(backend: CameraBackend) {
  const camera = new Camera({ backend });
  await camera.requestPermission();
  const [first] = await camera.devices();
  if (first === undefined) return null;
  const device = await camera.open(first.id);
  try {
    return await device.capturePhoto({ mime: "image/jpeg" });
  } finally {
    await device.close();
  }
}
```
```rust
use nsh_camera::{Camera, CameraError, Photo, PhotoOptions};

pub fn photo_from_first_camera(camera: &Camera) -> Result<Option<Photo>, CameraError> {
    camera.request_permission()?;
    let devices = camera.devices()?;
    let Some(first) = devices.first() else {
        return Ok(None);
    };
    let device = camera.open(&first.id)?;
    let photo = device.capture_photo(&PhotoOptions {
        mime: Some("image/jpeg"),
        ..PhotoOptions::default()
    });
    device.close()?;
    photo.map(Some)
}
```

`permission()` only reports the state: not determined, granted or denied. `requestPermission()` is the call that asks. It waits up to 60 seconds for the answer. Called from Rust on the main thread, it shows the prompt and returns `NotDetermined` at once.

Pass `rustBackend()` from `nsh-camera/rust` to use the native camera, or `webBackend()` from `nsh-camera` or `nsh-camera/web` on the web. Dropping a device, preview or recording in Rust without closing it releases the camera.

## Record video

A device runs one recording at a time. A second start fails with `ERR_CAMERA_IN_PROGRESS`. A session ends at the first `stop` or `cancel`, and any later call on it fails with `ERR_CAMERA_ALREADY_RESOLVED`.

```tsx
import type { CameraDevice } from "nsh-camera";

export async function recordClip(device: CameraDevice, wait: () => Promise<void>) {
  const session = await device.startRecording({
    resolution: { width: 1280, height: 720 },
    fps: 30,
    audio: true,
  });
  await wait();
  const clip = await session.stop();
  return clip.data;
}
```
```rust
use nsh_camera::{CameraDevice, CameraError, RecordingOptions, Resolution};

pub fn record_clip(device: &CameraDevice, wait: impl FnOnce()) -> Result<Vec<u8>, CameraError> {
    let session = device.start_recording(&RecordingOptions {
        resolution: Some(Resolution {
            width: 1280,
            height: 720,
        }),
        fps: Some(30),
        audio: true,
        ..RecordingOptions::default()
    })?;
    wait();
    let clip = session.stop()?;
    Ok(clip.data)
}
```

`audio` is off by default. When it is on and the microphone is refused, the start fails with `ERR_CAMERA_MIC_PERMISSION_DENIED`. A frame rate of zero or an empty MIME type fails with `ERR_CAMERA_INVALID_ARGUMENT`.

## Read preview frames

Start a preview, ask for one frame at a time, and close it. A frame is tightly packed RGBA8, top row first. `nextFrame` returns the newest frame and waits up to one second for one.

```tsx
import type { CameraDevice } from "nsh-camera";

export async function oneFrame(device: CameraDevice) {
  const preview = await device.startPreview();
  try {
    return await preview.nextFrame();
  } finally {
    await preview.close();
  }
}
```
```rust
use nsh_camera::{CameraDevice, CameraError, Frame};

pub fn one_frame(device: &CameraDevice) -> Result<Frame, CameraError> {
    let preview = device.start_preview()?;
    let frame = preview.next_frame();
    preview.close()?;
    frame
}
```

## Handle errors

Match on the code, not the message. In TSX, `asCameraError` turns any thrown value into a `CameraError`. In Rust, call `code()` or `kind()`.

With `rustBackend()`, the native side accepts `image/jpeg` and `image/heif` for photos and `video/mp4` for recordings. Anything else fails with `ERR_CAMERA_FORMAT_UNSUPPORTED`. `session.orientation()` returns the last value the crate reported and refreshes in the background, so it can be one call behind.

On the web, `webBackend()` accepts `image/jpeg`, `image/png` and `image/webp` for photos, and for recordings the MIME types the browser's `MediaRecorder` supports: without an explicit `mime`, MP4 is preferred where available and WebM otherwise. Requested resolutions and frame rates become exact track constraints and must be met. An orientation lock the browser cannot honor fails the start with `ERR_CAMERA_ORIENTATION_UNSUPPORTED`.
