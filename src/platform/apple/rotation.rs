#![allow(deprecated)]

use std::{
    ptr::NonNull,
    sync::{
        Once,
        atomic::{AtomicU8, Ordering},
        mpsc,
    },
    time::Duration,
};

use block2::RcBlock;
use dispatch2::DispatchQueue;
use objc2::MainThreadMarker;
use objc2_av_foundation::{AVCaptureConnection, AVCaptureVideoOrientation};
use objc2_foundation::{NSNotification, NSNotificationCenter};
use objc2_ui_kit::{UIDevice, UIDeviceOrientation, UIDeviceOrientationDidChangeNotification};

use crate::options::Orientation;

const MAIN_WAIT: Duration = Duration::from_secs(1);

const ORIENTATIONS: [(UIDeviceOrientation, Orientation); 4] = [
    (UIDeviceOrientation::Portrait, Orientation::PortraitUp),
    (
        UIDeviceOrientation::LandscapeLeft,
        Orientation::LandscapeLeft,
    ),
    (
        UIDeviceOrientation::LandscapeRight,
        Orientation::LandscapeRight,
    ),
    (
        UIDeviceOrientation::PortraitUpsideDown,
        Orientation::PortraitDown,
    ),
];

static CURRENT: AtomicU8 = AtomicU8::new(0);

pub(super) fn current() -> Orientation {
    ORIENTATIONS[usize::from(CURRENT.load(Ordering::Relaxed)) % ORIENTATIONS.len()].1
}

fn record(mtm: MainThreadMarker) {
    let held = UIDevice::currentDevice(mtm).orientation();
    // why: face up, face down and unknown keep the last way the device was held.
    let found = ORIENTATIONS.iter().position(|(device, _)| *device == held);
    if let Some(index) = found {
        CURRENT.store(index as u8, Ordering::Relaxed);
    }
}

pub(super) fn start() {
    on_main(|mtm| {
        static WATCH: Once = Once::new();
        WATCH.call_once(watch);
        UIDevice::currentDevice(mtm).beginGeneratingDeviceOrientationNotifications();
        record(mtm);
    });
}

pub(super) fn stop() {
    on_main(|mtm| UIDevice::currentDevice(mtm).endGeneratingDeviceOrientationNotifications());
}

fn watch() {
    let changed = RcBlock::new(|_: NonNull<NSNotification>| {
        if let Some(mtm) = MainThreadMarker::new() {
            record(mtm);
        }
    });
    // SAFETY: a constant name from UIKit, and the block only reads on the main thread.
    let observer = unsafe {
        NSNotificationCenter::defaultCenter().addObserverForName_object_queue_usingBlock(
            Some(UIDeviceOrientationDidChangeNotification),
            None,
            None,
            &changed,
        )
    };
    std::mem::forget(observer);
}

fn on_main(work: fn(MainThreadMarker)) {
    if let Some(mtm) = MainThreadMarker::new() {
        work(mtm);
        return;
    }
    let (sender, receiver) = mpsc::channel();
    DispatchQueue::main().exec_async(move || {
        if let Some(mtm) = MainThreadMarker::new() {
            work(mtm);
        }
        let _ = sender.send(());
    });
    let _ = receiver.recv_timeout(MAIN_WAIT);
}

pub(super) fn apply(connection: &AVCaptureConnection, orientation: Orientation) -> bool {
    let video = match orientation {
        Orientation::PortraitUp => AVCaptureVideoOrientation::Portrait,
        Orientation::PortraitDown => AVCaptureVideoOrientation::PortraitUpsideDown,
        Orientation::LandscapeLeft => AVCaptureVideoOrientation::LandscapeRight,
        Orientation::LandscapeRight => AVCaptureVideoOrientation::LandscapeLeft,
    };
    // SAFETY: the orientation is set only on a connection that supports it.
    unsafe {
        if !connection.isVideoOrientationSupported() {
            return false;
        }
        connection.setVideoOrientation(video);
    }
    true
}
