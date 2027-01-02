# Changelog

## [0.6.2] - 2026-12-30

- Require NSH 0.12.0.

## [0.6.1] - 2026-12-28

- New Cargo feature `microphone`, on by default. With `default-features = false` an app declares no microphone usage text, entitlement or Android permission, and a recording with audio answers `ERR_CAMERA_NOT_AVAILABLE`.
- The macOS checks passed locally on 2026-12-28 while GitHub's macOS runners were busy.

## [0.6.0] - 2026-12-28

- Real cameras on macOS, iOS, Android, Windows and Linux: the camera list, live preview, photos, and MP4 recording with sound. Until now every call answered `ERR_CAMERA_NOT_AVAILABLE`.
- `Camera::new()` uses the platform's camera. `LinuxBackend::system()`, `WindowsBackend::system()` and `AndroidBackend::system()` are new.
- A device, preview or recording that is dropped without closing releases the camera.
- TSX: camera calls no longer block the engine thread.
- Linux builds need the GStreamer development packages; recording also needs an H.264 and an AAC encoder. Android builds need the Android SDK and a JDK.
- Not built: capture on the web, the camera portal for sandboxed Linux apps, and HEIF photos on Linux.
- Tested on an Android 15 phone, Android emulators, and virtual cameras on Linux and Windows. Not tested yet with a camera on a Mac, an iPhone or iPad, or a USB webcam on Windows or Linux.
- The macOS Rust job's commands passed locally on 2026-12-28 while GitHub's macOS runners were busy.

## [0.5.0] - 2026-12-27

- Require NSH 0.11.1.

## [0.4.0] - 2026-12-24

- Require NSH 0.11.0.

## [0.3.0] - 2026-12-18

- Require NSH 0.10.0.

## [0.2.0] - 2026-12-09

- Require NSH 0.9.
- CI run [48341500401](https://github.com/SuperNSH/camera/actions/runs/48341500401) passed every Linux, Windows, Android and web job; with GitHub's macOS runners unavailable, the macOS and iOS jobs' commands passed locally on 2026-12-09.

## [0.1.0] - 2026-11-24

- First release on crates.io.
