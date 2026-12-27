---
title: Testing With Scripted Cameras
summary: Use FakeBackend in Rust and memoryBackend in TSX to script devices, permissions, frames and failures.
---

## Script a camera

Both backends start with no devices. Add one before you open it.

```tsx
import { Camera } from "nsh-camera";
import { memoryBackend } from "nsh-camera/memory";

export function scripted() {
  const backend = memoryBackend();
  backend.withDevices([{ id: "front", name: "Front camera", position: "front" }]);
  return { backend, camera: new Camera({ backend }) };
}
```
```rust
use std::sync::Arc;

use nsh_camera::{Camera, CameraId, CameraInfo, CameraPosition, FakeBackend};

pub fn scripted() -> (Arc<FakeBackend>, Camera) {
    let backend = Arc::new(FakeBackend::new());
    backend.with_devices(vec![CameraInfo {
        id: CameraId("front".to_owned()),
        name: "Front camera".to_owned(),
        position: CameraPosition::Front,
    }]);
    let camera = Camera::with_backend(backend.clone());
    (backend, camera)
}
```

## Force failures

```tsx
import type { MemoryCamera } from "nsh-camera/memory";

export function breakThings(backend: MemoryCamera) {
  backend.denyPermissionOnce();
  backend.failOpenWith("ERR_CAMERA_DEVICE_BUSY");
  backend.interruptRecording();
}
```
```rust
use nsh_camera::{CameraError, ErrorKind, FakeBackend};

pub fn break_things(backend: &FakeBackend) {
    backend.deny_permission_once();
    backend.fail_open_with(CameraError::new(ErrorKind::DeviceBusy));
    backend.interrupt_recording();
}
```

The open failure fires once, on a known id. `interruptRecording` makes the next `stop` fail with `ERR_CAMERA_INTERRUPTED`.

## Feed data

Without queued data, photos and recordings are empty, 1920 by 1080 unless you asked for another size. A preview with no queued frames fails with `ERR_CAMERA_NOT_AVAILABLE`.

```tsx
import type { MemoryCamera } from "nsh-camera/memory";

export function feed(backend: MemoryCamera) {
  backend.queueFrames([
    { data: new Uint8Array(4), resolution: { width: 1, height: 1 }, orientation: "portrait-up" },
  ]);
  backend.queueRecordingData(new Uint8Array([1, 2, 3]));
}
```
```rust
use nsh_camera::{FakeBackend, Frame, Orientation, Resolution};

pub fn feed(backend: &FakeBackend) {
    backend.queue_frames(vec![Frame {
        data: vec![0; 4],
        resolution: Resolution {
            width: 1,
            height: 1,
        },
        orientation: Orientation::PortraitUp,
    }]);
    backend.queue_recording_data(vec![1, 2, 3]);
}
```

The test suites show each rule in use: [TSX tests](https://github.com/SuperNSH/camera/blob/master/examples/tsx-app/tests/camera.test.tsx) and [Rust tests](https://github.com/SuperNSH/camera/blob/master/tests/fake_backend.rs).
