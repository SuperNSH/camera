---
title: Basic Capture Screen
summary: A screen that asks for permission and takes a photo from a scripted camera.
---

## Complete screen

These screens run on a scripted camera, so they work without one. Pass `rustBackend()` from `nsh-camera/rust` for the real camera.

```tsx
import { mount, signal, Text, View } from "nsh";
import { asCameraError, Camera } from "nsh-camera";
import { memoryBackend } from "nsh-camera/memory";

const camera = new Camera({
  backend: memoryBackend({ devices: [{ id: "studio", name: "Studio camera", position: "back" }] }),
});
const status = signal("Ready");

async function capture() {
  try {
    await camera.requestPermission();
    const device = await camera.open("studio");
    const photo = await device.capturePhoto();
    await device.close();
    status.set(`${photo.resolution.width}x${photo.resolution.height} ${photo.mime}`);
  } catch (error: unknown) {
    status.set(asCameraError(error).code);
  }
}

function App() {
  return (
    <View class="flex-1 gap-3 p-4">
      <Text class="text-foreground">{status()}</Text>
      <Text role="button" onPress={capture} class="rounded-(--radius) bg-muted px-3 py-2">
        Capture photo
      </Text>
    </View>
  );
}

mount(App);
```
```rust
use std::sync::Arc;

use nsh_camera::{Camera, CameraId, CameraInfo, CameraPosition, FakeBackend, PhotoOptions};
use nsh_core::prelude::*;

pub fn scripted_camera() -> Camera {
    let backend = Arc::new(FakeBackend::new());
    backend.with_devices(vec![CameraInfo {
        id: CameraId("studio".to_owned()),
        name: "Studio camera".to_owned(),
        position: CameraPosition::Back,
    }]);
    Camera::with_backend(backend)
}

pub fn screen(camera: Camera) -> impl IntoElement {
    let status = signal("Ready".to_owned());

    let capture = move || {
        let answer = camera.request_permission().and_then(|_| {
            let device = camera.open(&CameraId("studio".to_owned()))?;
            let photo = device.capture_photo(&PhotoOptions::default())?;
            device.close()?;
            Ok(photo)
        });
        match answer {
            Ok(photo) => status.set(format!(
                "{}x{} {}",
                photo.resolution.width, photo.resolution.height, photo.mime
            )),
            Err(error) => status.set(error.code().to_owned()),
        }
    };

    view()
        .flex_1()
        .gap_6()
        .child(text(move || status.get()))
        .child(
            view()
                .role(AccessibilityRole::Button)
                .label("Capture photo")
                .on_press(capture)
                .child(text("Capture photo")),
        )
}
```

Full apps with tests: [demo](https://github.com/SuperNSH/camera/blob/master/examples/demo/App.tsx), [Rust app](https://github.com/SuperNSH/camera/blob/master/examples/rust-app/src/lib.rs).
