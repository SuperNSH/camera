# Decisions

Each entry says what was chosen and why. `docs/goals.md` states the goals, the exactly-once contract, the error table and where each claim is proven.

## The repo uses the unified root layout

The crate package lives at the root: `Cargo.toml`, `src/`, `tests/`, `tsx/` and `nsh.json`, with `examples/` excluded from the workspace. This replaced an earlier `crates/nsh-camera` + `packages/nsh-camera` split, which itself replaced a single root crate. The reason is the org standard: one crate, one TSX tree, one `tsx/` entry, examples at the root, and CI that packages the demo for every target.

Consequence: two test suites, one per side, and CI gates both. Every rule in `docs/goals.md` is proven twice, once in Rust and once in TypeScript.

## The crate depends on nsh-core and each platform's own bindings

`nsh-core = "0.11.1"` for the TSX binding below. Platform crates are target dependencies, so a build only compiles its own. Apple uses the `objc2` family and `block2` and `dispatch2`, the same bindings the sibling microphone crate uses, under MIT or Apache-2.0 compatible licences.

`src/platform/` holds one link-layer seam per platform, so the scripted tests run on every host. `new()` on a platform backend is unwired and answers `ERR_CAMERA_NOT_AVAILABLE`; `default_backend()` picks the wired one for the target.

## Apple captures with one AVFoundation session per open device

`AVCaptureVideoDataOutput` gives the preview frames, `AVCapturePhotoOutput` the photos, and `AVAssetWriter` writes the recording from the same frames. `AVCaptureMovieFileOutput` is not used, so preview and recording share one video output. The writer's temporary file is deleted when the recording is stopped, cancelled or dropped.

- A camera already open in this process is `ERR_CAMERA_DEVICE_BUSY` for a second open.
- A recording adds the microphone only while it runs.
- While recording, a photo at another resolution is `ERR_CAMERA_FORMAT_UNSUPPORTED`, because changing the format would end the movie.
- On iOS the video is rotated to match the way the device is held. A recording keeps its starting orientation; `orientation()` reports the current one. The older `videoOrientation` calls are used because NSH runs on iOS 15.
- A Mac camera does not turn. It reports `landscape-left`, and no other orientation can be locked.
- Newer camera types are named by their string values, so the app still starts on the oldest supported systems.

## Windows captures with Media Foundation

An `IMFSourceReader` on its own thread gives the frames, WIC encodes photos, `IMFSinkWriter` writes the recording and WASAPI reads the microphone, all through the `windows` crate. nokhwa is not used: it does not record MP4 or capture sound.

- A second open of a camera already open in this process is `ERR_CAMERA_DEVICE_BUSY`.
- There is no prompt for desktop apps, so the permission is read from the privacy switches in the registry. A per-package switch is not read; `open()` reports it.
- A camera does not turn. It reports `landscape-left`, as on a Mac, and no other orientation can be locked.
- While recording, a photo at another resolution is `ERR_CAMERA_FORMAT_UNSUPPORTED`, because changing the format would end the movie.
- The writer's temporary file is deleted when the recording is stopped, cancelled or dropped.
- The test camera is a media source registered with `MFCreateVirtualCamera`. It runs on the Windows 11 arm64 runner only, because Windows Server answers "access denied" when it starts.

## The native TSX binding is wired

`native.rs` exposes `#[native_module("nsh-camera/native")]` with a `NativeCamera` `#[class]`, on the plain-value rule of the qr-code crate: plain arguments, plain results, rejections that carry a `code`. The earlier note deferred it because devices, previews and recordings are handles and frames are bytes; with `nsh-core` 0.8.1 in hand the design is: the class keeps open devices, previews and recordings in a handle table, TSX holds the numbers, and bytes cross as `Vec<u8>` / `Uint8Array`. A closed handle stays in the table, so a second call is `ERR_CAMERA_ALREADY_RESOLVED` from the device and not an unknown handle. `tsx/rust.ts` is `rustBackend()` over it, `nsh.json` exports `nsh-camera/rust`, and `asCameraError` reads the `code` a native rejection carries. `examples/tsx-app/tests/rust.test.tsx` checks that codes survive the crossing. TypeScript's `RecordingSession.orientation()` is synchronous and the crate's answer is not, so `rustBackend()` returns the last orientation the crate reported and refreshes it in the background: it can lag one call behind a turn.

CI run 47923602251 ran this code and its tests (`native.rs` unit tests, `tests/rust.test.tsx`, the two `asCameraError` tests in `errors.test.tsx`); the `rust` and `typescript` jobs passed.

## Rust calls are synchronous; TypeScript wraps them in Promises

The Rust API is synchronous. A call may block while the platform works, always with a bounded wait, and then returns an answer, a coded error or a cancel. TypeScript wraps the same calls in Promises. The native binding runs each blocking call on NSH's blocking threads, so the engine thread never waits for the camera.

`request_permission()` waits up to 60 seconds for the user's answer on a worker thread. On the main thread it cannot wait, because the prompt needs that thread: it shows the prompt and returns `NotDetermined` at once.

`next_frame()` waits up to one second for a frame. Frames are tightly packed RGBA8, top row first, and the newest one wins.

The semantics are identical on both sides — exactly-once, the same codes, the same sentences. A behavior change lands in both, with a test in both; the same rule is in AGENTS.md.

## Dropping a handle releases the camera

Dropping a device, a preview or a recording without closing it releases it: a preview closes, a recording is cancelled, and the device closes when its last recording is gone. The shared layer does this, so every backend gets it.

## Error codes follow the org scheme

`ERR_CAMERA_*`, as biometrics uses `ERR_BIOMETRICS_*`: 14 kinds, one stable code per failure mode, each absorbing the reference failure modes it covers. getUserMedia's `NotFoundError` folds into `NOT_AVAILABLE`, its `NotReadableError` into `DEVICE_BUSY`, its `OverconstrainedError` into `FORMAT_UNSUPPORTED`; Android's `MAX_CAMERAS_IN_USE` into `DEVICE_BUSY`; iOS's restricted authorization into `PERMISSION_RESTRICTED`; React Native's `deniedForever` into `PERMISSION_PERMANENTLY_DENIED`; Flutter's `A video recording is already started` into `IN_PROGRESS`; `AVCaptureSession` interruptions into `INTERRUPTED`. The full table is in `docs/goals.md`.

The `Display` sentences are mirrored word-for-word in the TypeScript `MESSAGES` object, so an error reads identically on both sides, and `asCameraError` maps anything unknown to `ERR_CAMERA_BACKEND`: no error crosses without a code.

## Permission asks once, then Settings only

iOS asks once: `request_permission()` from `NotDetermined` shows the system prompt, a grant resolves `Ok(Granted)`, and a decline resolves `ERR_CAMERA_PERMISSION_DENIED` and turns the state `Denied` permanently. From then on only Settings can grant it, and `request_permission()` resolves `ERR_CAMERA_PERMISSION_PERMANENTLY_DENIED`. Android's don't-ask-again maps to the same permanent code, and React Native's `deniedForever` with it. A restricted device (parental controls) is its own code, `ERR_CAMERA_PERMISSION_RESTRICTED`. `permission()` reports `Denied` for both permanent and restricted, because an app branches on whether it may use the camera, not on why it may not — and `permission()` only reports; it never asks.

The microphone check rides on `RecordingOptions.audio`, which defaults to `false`. A recording with `audio: true` checks the microphone permission first, and a decline resolves `ERR_CAMERA_MIC_PERMISSION_DENIED` with no recording started.

## Recording data is returned in memory

A recording comes back as bytes in memory. No file paths: Flutter's `XFile`/`videoOutputPath` and React Native's `saveToFile` are non-goals.

Consequence: a long recording costs memory, and an app that wants a file writes it itself. The gain is a seam that runs and tests on every CI runner with no filesystem involved.

## One recording per device

Flutter's guard is the model: `startRecording` called twice throws `A video recording is already started`. Here, a second `start_recording` while one runs resolves `ERR_CAMERA_IN_PROGRESS`.

The running session resolves at the first of `stop()` or `cancel()`. A later `stop()`, a later `cancel()`, and a `cancel()` after a failed `stop()` all resolve `ERR_CAMERA_ALREADY_RESOLVED`. One session, one resolution.

## Web stays out of scope

`docs/brief.md` names no web camera option. `camera_web` exists in the Flutter reference, but the brief's recommended path — nokhwa on desktop, CameraX and AVFoundation behind one native trait per platform — has no web, so there is no web backend and no web surface here. `camera_web` is enumerated in `docs/parity.md` only to say Not covered.

## Versions

Each platform's crates are checked on the registry before they are pinned, as `docs/brief.md` requires. Apple: `objc2` 0.6 with the 0.3 framework crates.

The NSH relationship is settled, per `.refs/nsh`: TSX apps import `"nsh"` (`mount`, `signal`, `Text`, `View`) and `"nsh/test"` (`test`, `expect`), and this package follows biometrics' consumption pattern. CI installs NSH with the same installer biometrics uses, at 0.10.1 (0.10.0 earlier on 2026-12-18; 0.9.0 since 2026-12-09; 0.8.1 since the unified layout migration on 2026-12-08; 0.8.0 before).

## The STEP 0 reference set

Cloned by the orchestrator before this work started; read-only reference material.

- `.refs/flutter-packages` — flutter/packages, shallow sparse clone. At HEAD the camera plugin lives under `packages/camera/` as a parent of the federated packages: camera (app-facing), camera_platform_interface, camera_android, camera_android_camerax, camera_avfoundation, camera_web, camera_windows.
- `.refs/react-native-vision-camera` — mrousavy/react-native-vision-camera. The package lives at packages/react-native-vision-camera (src/ index.ts re-exports devices, hooks, nitro specs, views, threading, utils; VisionCamera factory).
- `.refs/expo` — sparse clone of packages/expo-camera only. Reference-only per docs/brief.md; NOT part of the parity contract.
- `.refs/nokhwa` — l1npengtul/nokhwa. The future desktop backend; no version pinned this release.
- `.refs/nsh` — longbridge/nsh. Rust crates under crates/ (nsh-core, nsh-js, nsh-testing, nsh-engine, platform crates); TSX apps import "nsh" (mount, signal, Text, View) and "nsh/test" (test, expect).
- `.refs/biometrics` — SuperNSH/biometrics, the org layout exemplar. The checkout is the earlier crates/ + packages/ form: root Cargo.toml workspace with crates/nsh-biometrics, packages/nsh-biometrics (TSX package with nsh.json, App.tsx, src/, tests/), docs/{brief,decisions,parity}.md, and .github/workflows/ci.yml; upstream has since moved to the unified root layout this repo uses.
