---
title: Rust & TSX API
summary: Public exports of nsh-camera in Rust and TSX.
---

## TSX exports

From `"nsh-camera"`:

- **Classes**: `Camera`, `CameraDevice`, `PreviewStream`, `RecordingSession`, `CameraError`.
- **Functions**: `memoryBackend`, `webBackend`, `asCameraError`, `cameraError`.
- **Backend types**: `CameraBackend`, `CameraDeviceBackend`, `PreviewBackend`, `RecordingSessionBackend`.
- **Data types**: `CameraInfo`, `CameraPosition`, `PermissionState`, `Resolution`, `Orientation`, `PhotoOptions`, `Photo`, `RecordingOptions`, `Recording`, `Frame`, `CameraErrorCode`.
- **Memory types**: `MemoryCamera`, `MemoryCameraConfig`, `MemoryDevice`.
- **Web types**: `WebBackendOptions`, `WebTimeouts`.

From `"nsh-camera/rust"`: `rustBackend`.

From `"nsh-camera/memory"`: `memoryBackend`, `MemoryCamera`, `MemoryCameraConfig`, `MemoryDevice`.

From `"nsh-camera/web"`: `webBackend`, `WebBackendOptions`, `WebTimeouts`.

`webBackend()` uses `getUserMedia`, `enumerateDevices`, the Permissions API, a hidden video element with a canvas, `ImageCapture` where available and `MediaRecorder`. It needs a secure context (HTTPS or localhost) and a camera-allowed page; iframes need `allow="camera"`. The Rust API has no web backend: on wasm32 `rustBackend()` answers `ERR_CAMERA_NOT_AVAILABLE`.

| Object | Methods |
|---|---|
| `Camera` | `permission`, `requestPermission`, `devices`, `open(id)` |
| `CameraDevice` | `capturePhoto(options?)`, `startPreview`, `startRecording(options?)`, `close` |
| `PreviewStream` | `nextFrame`, `close` |
| `RecordingSession` | `orientation`, `stop`, `cancel` |

| Option | Fields |
|---|---|
| `PhotoOptions` | `resolution`, `mime` |
| `RecordingOptions` | `resolution`, `fps`, `mime`, `audio`, `orientation` |

## Rust exports (`nsh_camera`)

- **Core**: `Camera`, `CameraDevice`, `PreviewStream`, `RecordingSession`.
- **Backend traits**: `Backend`, `DeviceBackend`, `PreviewBackend`, `RecordingBackend`.
- **Test backend**: `FakeBackend`.
- **Data types**: `CameraId`, `CameraInfo`, `CameraPosition`, `PermissionState`, `Resolution`, `Orientation`, `PhotoOptions`, `Photo`, `RecordingOptions`, `Recording`, `Frame`.
- **Errors**: `CameraError` (`new`, `with_status`, `kind`, `status`, `code`), `ErrorKind` (`code`, `message`).
- **Platform backends**: `AppleBackend`, `AndroidBackend`, `LinuxBackend`, `WindowsBackend`, `UnsupportedBackend`. `new()` on these types is unwired; `Camera::new()` picks the wired one. `AppleBackend::system()` is AVFoundation, on macOS and iOS only. `WindowsBackend::system()` is Media Foundation, on Windows only.
- **Native module**: `NativeCamera`, registered as `nsh-camera/native`.

The methods match the TSX table in snake case and are synchronous. `Camera` also has `new`, which uses the platform's backend, and `with_backend`.

To supply your own capture code, implement `Backend` and pass it to `Camera::with_backend`. The link traits behind the platform backends are not exported.

## Error codes

| Code | Meaning |
|---|---|
| `ERR_CAMERA_NOT_AVAILABLE` | No device, unknown id, or no capture service here |
| `ERR_CAMERA_PERMISSION_DENIED` | The permission was declined |
| `ERR_CAMERA_PERMISSION_PERMANENTLY_DENIED` | Only system settings can grant it |
| `ERR_CAMERA_PERMISSION_RESTRICTED` | Blocked, for example by parental controls |
| `ERR_CAMERA_MIC_PERMISSION_DENIED` | A recording asked for audio and the microphone was declined |
| `ERR_CAMERA_DEVICE_BUSY` | Another app holds the camera |
| `ERR_CAMERA_FORMAT_UNSUPPORTED` | Format, size or frame rate not supported |
| `ERR_CAMERA_IN_PROGRESS` | A recording is already running |
| `ERR_CAMERA_INTERRUPTED` | The recording was interrupted |
| `ERR_CAMERA_ORIENTATION_UNSUPPORTED` | The orientation cannot be honored |
| `ERR_CAMERA_CANCELLED` | The recording was cancelled |
| `ERR_CAMERA_BACKEND` | The platform camera service failed |
| `ERR_CAMERA_INVALID_ARGUMENT` | An argument is empty or not allowed |
| `ERR_CAMERA_ALREADY_RESOLVED` | The device, stream or session is already finished |

Source: [`tsx/index.ts`](https://github.com/SuperNSH/camera/blob/master/tsx/index.ts) and [`src/lib.rs`](https://github.com/SuperNSH/camera/blob/master/src/lib.rs).
