# Goals

What this repo is building, the contract every implementation honors, and where each claim is proven. The choices behind these goals are in [decisions.md](decisions.md).

## Goal

Photo capture, video recording and live preview for Native Shell apps, as one Rust crate at the repository root and one TypeScript module in `tsx/`, with the same API names and the same behavior. The surface: `devices()` and `open()`, `capture_photo()`, a recording through `start_recording()`, `stop()` and `cancel()`, preview frames through `next_frame()` and `close()`, permissions through `permission()` and `request_permission()`, and a running recording's orientation through `orientation()`, with `RecordingOptions.audio` carrying the microphone question.

Tests run on both sides: a behavior change lands in both, with a test in both. The layout is the org's unified root layout — crate package at the root, TSX in `tsx/`, docs here, and the demo, TSX app and Rust app in `examples/`.

## Platform scope

Apple through AVFoundation, Android through Camera2, Windows through Media Foundation and Linux through GStreamer, each behind a link-layer seam in `src/platform/`. `default_backend()` picks the one for the target. Apple, Android, Windows and Linux are wired. A platform that is not wired resolves `ERR_CAMERA_NOT_AVAILABLE`.

The web is served by the TSX `webBackend()` in `tsx/web.ts`, built on `getUserMedia`, `enumerateDevices`, the Permissions API, a hidden video element with a canvas, `ImageCapture` where present and `MediaRecorder`. There is no Rust platform seam for the web: `Camera::new()` and `rustBackend()` on wasm32 stay unwired and resolve `ERR_CAMERA_NOT_AVAILABLE`.

## The exactly-once contract

Every implementation, real or fake, honors these rules.

- Each call resolves exactly once: success, a coded failure, or a cancel. It never hangs and never panics.
- A recording resolves at the first of `stop()` or `cancel()`. A later `stop()` or `cancel()` on the same session resolves `ERR_CAMERA_ALREADY_RESOLVED`. A `stop()` that returns `Err` — `ERR_CAMERA_INTERRUPTED`, for example — also resolves the session; a `cancel()` after it is `ERR_CAMERA_ALREADY_RESOLVED`.
- One recording per device at a time. `start_recording` while one runs resolves `ERR_CAMERA_IN_PROGRESS`; Flutter throws `A video recording is already started` for the same case.
- A device's `close()` resolves once, `Ok` on success. Any later call on that device resolves `ERR_CAMERA_ALREADY_RESOLVED`.
- A preview's `close()` resolves once. `next_frame()` after close resolves `ERR_CAMERA_ALREADY_RESOLVED`; `next_frame()` with no frame available resolves `ERR_CAMERA_NOT_AVAILABLE`.
- Permission asks once on iOS, and after that only Settings can change it. `request_permission()` from `NotDetermined` asks once: a grant resolves `Ok(Granted)`; a decline resolves `Err(ERR_CAMERA_PERMISSION_DENIED)` and the state becomes `Denied` permanently. `request_permission()` while already `Denied` resolves `Err(ERR_CAMERA_PERMISSION_PERMANENTLY_DENIED)`. A restricted device (parental controls) resolves `Err(ERR_CAMERA_PERMISSION_RESTRICTED)`, and `permission()` reports `Denied` for it. `permission()` only reports the state; it never asks.
- `devices()` returns the platform list, `Ok` with an empty vec when none are present. `open()` with an id matching no device resolves `Err(ERR_CAMERA_NOT_AVAILABLE)`; a device held elsewhere resolves `Err(ERR_CAMERA_DEVICE_BUSY)`.
- `capture_photo` with a resolution, mime or fps the device cannot deliver resolves `Err(ERR_CAMERA_FORMAT_UNSUPPORTED)`. An empty id, an empty mime or a zero fps resolves `Err(ERR_CAMERA_INVALID_ARGUMENT)` before the device is touched.
- Recording with `audio: true` checks the microphone permission first; a decline resolves `Err(ERR_CAMERA_MIC_PERMISSION_DENIED)` and no recording starts. `audio` defaults to `false`.
- An orientation change while recording is not an error: the session keeps running and `orientation()` reports the new value. A locked orientation the platform cannot honor fails the recording at start with `Err(ERR_CAMERA_ORIENTATION_UNSUPPORTED)`.
- An OS interruption while recording — the app backgrounded, a phone call — surfaces at `stop()` as `Err(ERR_CAMERA_INTERRUPTED)`.
- A link layer that is not wired resolves `Err(ERR_CAMERA_NOT_AVAILABLE)` everywhere.
- Android may ask twice: a first decline resolves `Err(ERR_CAMERA_PERMISSION_DENIED)`, and `request_permission()` prompts again. Once Android stops prompting it resolves `Err(ERR_CAMERA_PERMISSION_PERMANENTLY_DENIED)`.

## The error table

`src/error.rs` and `tsx/errors.ts` define exactly these 14 kinds and stable codes, no more and no fewer. The Meaning column is the exact sentence the Rust `Display` writes and the TypeScript `MESSAGES` object carries, word for word.

| Kind | Code | Meaning | What maps onto it |
|---|---|---|---|
| `NotAvailable` | `ERR_CAMERA_NOT_AVAILABLE` | No camera matches here: no device, an unknown id, or no capture service on this platform. | getUserMedia `NotFoundError` or an unsatisfied `deviceId` constraint; a simulator with no camera; `open()` with an unknown id; any call through an unwired link; on the web, missing `mediaDevices`, `document` or `MediaRecorder`, or a track that ended |
| `PermissionDenied` | `ERR_CAMERA_PERMISSION_DENIED` | The camera permission was declined. Grant it in the system settings. | a declined first ask on iOS or Android; getUserMedia `NotAllowedError` or `SecurityError`; React Native's `denied` |
| `PermissionPermanentlyDenied` | `ERR_CAMERA_PERMISSION_PERMANENTLY_DENIED` | The camera permission was permanently declined. Only the system settings can grant it. | React Native's `deniedForever`; Android's don't-ask-again; `request_permission()` after the state became `Denied`; on the web, a `denied` permissions query |
| `PermissionRestricted` | `ERR_CAMERA_PERMISSION_RESTRICTED` | The camera permission is restricted, for example by parental controls, and cannot be requested. | iOS `.restricted` from `AVCaptureDevice.authorizationStatus` |
| `MicPermissionDenied` | `ERR_CAMERA_MIC_PERMISSION_DENIED` | The microphone permission was declined, and the recording asked for audio. | a microphone decline with `RecordingOptions.audio: true` — iOS record permission denied, Android `RECORD_AUDIO` denied, on the web a refused `getUserMedia({audio: true})`; no recording starts |
| `DeviceBusy` | `ERR_CAMERA_DEVICE_BUSY` | The camera is in use by another app or process. | getUserMedia `NotReadableError`; Android `MAX_CAMERAS_IN_USE`; a camera another app holds |
| `FormatUnsupported` | `ERR_CAMERA_FORMAT_UNSUPPORTED` | The device cannot deliver the requested format, resolution, or frame rate. | getUserMedia `OverconstrainedError`; a resolution, mime or fps with no matching device format; on the web, a refused exact constraint or settings mismatch, an unsupported photo mime or canvas type, or an unsupported explicit recording mime |
| `InProgress` | `ERR_CAMERA_IN_PROGRESS` | Another recording is already running on this device. | Flutter's `A video recording is already started`; a second `start_recording` on the same device |
| `Interrupted` | `ERR_CAMERA_INTERRUPTED` | The recording was interrupted, for example by backgrounding the app or a phone call. | an `AVCaptureSession` interruption (phone call, backgrounding), surfaced at `stop()`; any OS interruption of a running session; on the web, a muted track or one that ends during a recording |
| `OrientationUnsupported` | `ERR_CAMERA_ORIENTATION_UNSUPPORTED` | This platform cannot honor the requested recording orientation. | a locked orientation the platform cannot honor, refused at recording start; on the web, a missing or refused `screen.orientation.lock()` |
| `Cancelled` | `ERR_CAMERA_CANCELLED` | The recording was cancelled before it finished. | nothing this release — reserved for a future cancel-before-finish surfacing; `cancel()` resolves `Ok`/void, and a later call gets `ERR_CAMERA_ALREADY_RESOLVED` |
| `Backend` | `ERR_CAMERA_BACKEND` | The platform's camera service failed. | Android `CameraAccessException` beyond the named cases; any unexpected platform failure; the TypeScript `asCameraError` fallback for unknown errors; on the web, a failed video start, canvas or recorder failure, or an unanswered prompt past its bound |
| `InvalidArgument` | `ERR_CAMERA_INVALID_ARGUMENT` | An argument is empty or not allowed on this platform. | an empty device id; an empty mime; a zero fps — all refused before the device is touched |
| `AlreadyResolved` | `ERR_CAMERA_ALREADY_RESOLVED` | The operation already resolved; it cannot resolve again. | a second `stop()` or `cancel()` on the same session; any call on a closed device; `next_frame()` after preview close |

## The edge-case table

Every reference edge case, mapped to its named test on both sides. The names are the contract: the Rust function in `tests/edge_cases.rs` and the TypeScript title in `examples/tsx-app/tests/edge-cases.test.tsx` are exactly these.

| Edge case | Rust test | TypeScript test |
|---|---|---|
| iOS asks once, then only Settings can change the permission | `permission_denied_on_ios_asks_once_then_requires_settings` | `permission_denied_on_ios_asks_once_then_requires_settings` |
| A restricted device (parental controls) | `restricted_permission_maps_to_permission_restricted` | `restricted_permission_maps_to_permission_restricted` |
| A simulator with no camera | `simulator_without_camera_reports_not_available` | `simulator_without_camera_reports_not_available` |
| The camera is held by another app or process | `device_busy_reports_device_busy` | `device_busy_reports_device_busy` |
| The microphone is declined for a recording with audio | `mic_permission_denied_fails_recording_with_audio` | `mic_permission_denied_fails_recording_with_audio` |
| The orientation changes while a recording runs | `orientation_change_while_recording_updates_session` | `orientation_change_while_recording_updates_session` |
| A locked orientation the platform cannot honor | `orientation_lock_platform_cannot_honor_is_orientation_unsupported` | `orientation_lock_platform_cannot_honor_is_orientation_unsupported` |
| The app is backgrounded mid-recording, or a call arrives | `backgrounded_interruption_resolves_recording_as_interrupted` | `backgrounded_interruption_resolves_recording_as_interrupted` |
| The caller cancels the recording | `caller_cancel_resolves_recording_as_cancelled` | `caller_cancel_resolves_recording_as_cancelled` |
| A second recording starts while the first runs | `second_recording_while_first_runs_is_in_progress` | `second_recording_while_first_runs_is_in_progress` |
| The device cannot deliver the requested format | `unsupported_format_reports_format_unsupported` | `unsupported_format_reports_format_unsupported` |
| A closed preview has no frames | `closed_preview_has_no_frames` | `closed_preview_has_no_frames` |
| An empty id, an empty mime or a zero fps | `invalid_arguments_report_invalid_argument` | `invalid_arguments_report_invalid_argument` |
| A recording the device cannot format | `unsupported_recording_format_reports_format_unsupported` | `unsupported_recording_format_reports_format_unsupported` |
| `audio` is off unless asked for | `recording_audio_defaults_to_false` | `recording_audio_defaults_to_false` |

## Acceptance criteria

These are the finish conditions, not a status report; `docs/parity.md` tracks what CI has actually run.

| Criterion | Proven by |
|---|---|
| One stable code and one locked sentence per failure mode, the same 14 on both sides | `tests/error_codes.rs` (`every_kind_carries_its_locked_sentence`); `examples/tsx-app/tests/errors.test.tsx` |
| Every call resolves exactly once, and later calls on a resolved operation get `ERR_CAMERA_ALREADY_RESOLVED` | `tests/exactly_once.rs`; `examples/tsx-app/tests/device.test.tsx` |
| The reference edge cases behave as mapped above | the edge-case table |
| Scripted fake and memory backends drive the whole surface without a device | `tests/fake_backend.rs`; `examples/tsx-app/tests/camera.test.tsx` and `examples/tsx-app/tests/device.test.tsx` |
| Every unwired bridge resolves `ERR_CAMERA_NOT_AVAILABLE` | `tests/bridges.rs`: `apple_bridge_reports_not_available`, `android_bridge_reports_not_available`, `windows_bridge_reports_not_available`, `linux_bridge_reports_not_available`, `unsupported_backend_reports_not_available` |
| Dropping a device, preview or recording releases it | `tests/release.rs` |
| The Windows backend lists, takes photos, previews, records MP4, follows the privacy switch and survives unplugging | `tests/windows-camera/` against a virtual camera on the Windows 11 arm64 runner |
| Windows writes H.264 and AAC into an MP4 and encodes JPEG | `src/platform/windows/writer.rs` and `media.rs` on the Windows runner |
| The Apple backend lists cameras, refuses an unknown one and writes H.264 and AAC into an MP4 | `src/platform/apple/system.rs` and `writer_tests.rs` on the macOS runner, which has no camera |
| Android captures, records and survives the background | the `android-camera` CI job on API 30 and 34 emulators |
| The TSX web backend honors the contract across permissions, listing, photos, preview, recordings and interruptions | `examples/tsx-app/tests/web.test.tsx` with mocked browser APIs; `examples/web-app/tests/web.test.tsx` in headless Chrome with fake media devices in the `web-camera` CI job |
| Rust gates and the TypeScript typecheck, build and test pass | `.github/workflows/ci.yml`, which never runs on a developer machine |

## Non-goals

- Torch and flash: a hardware control the API does not carry.
- Zoom: the same.
- Exposure and focus control: cameras use their automatic modes.
- White balance: the same.
- Video stabilization: a capture-session configuration the seams do not carry yet.
- Zero-shutter-lag: an Android capture mode the API does not carry.
- JPEG quality control: the platform's default is used.
- YUV plane access: frame data stays opaque bytes this release.
- Preview pause/resume: a preview has `next_frame()` and `close()`; a pause is the app not calling `next_frame()`.
- Video pause/resume: a session resolves exactly once, and pause/resume would add mid-session states the references disagree on.
- Max-duration and max-file-size auto-stops: the data lives in memory, so limits are the app's to enforce.
- Persistent recording: the library returns bytes and writes nothing (see [decisions.md](decisions.md)).
- File-path output: no filesystem in the seam keeps it testable on every runner (see [decisions.md](decisions.md)).
- Reactive hooks and signals: the surface is commands and one-shot reads; no camera state streams to a view.
- The `<Camera>` preview widget: a preview view needs the NSH view layer in hand; this release ships the API.
- Frame processors and worklet threading: frames cross the native boundary as polled `Uint8Array`s now (see [decisions.md](decisions.md)), and a worklet thread is an NSH runtime feature this crate does not add.
- Barcode, depth, location, skia and resizer analyzers: they run on frame data, which stays opaque this release.
- Rust on wasm32: the Rust `Camera` API stays unwired on the web; the web backend is TSX only.
- Proof on real hardware in CI: the runners have no camera.

## References

The STEP 0 reference table — which checkouts were cloned, and what each is for — lives in [decisions.md](decisions.md). `docs/brief.md` holds the research brief this area grew from.
