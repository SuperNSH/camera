use std::{
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        mpsc::{self, RecvTimeoutError, Sender},
    },
    thread,
    time::Duration,
};

use windows::{
    Win32::{
        Foundation::ERROR_SUCCESS,
        System::Registry::{
            HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW,
        },
    },
    core::{HSTRING, w},
};

use super::{
    LinkFailure, LinkPermission, WindowsLink,
    device::{self, Command, Message, Reply},
    logic::{Consent, TIMED_OUT, consent_permission, failure_from_hresult},
    media::{self, Runtime},
};
use crate::options::{
    CameraId, CameraInfo, Frame, Orientation, Photo, PhotoOptions, Recording, RecordingOptions,
};

fn consent_value(root: HKEY, key: &str) -> Option<String> {
    let mut text = [0_u16; 32];
    let mut bytes = size_of_val(&text) as u32;
    // SAFETY: `text` is writable for `bytes` bytes.
    let status = unsafe {
        RegGetValueW(
            root,
            &HSTRING::from(key),
            w!("Value"),
            RRF_RT_REG_SZ,
            None,
            Some(text.as_mut_ptr().cast()),
            Some(&mut bytes),
        )
    };
    let end = text.iter().position(|&c| c == 0).unwrap_or(text.len());
    (status == ERROR_SUCCESS).then(|| String::from_utf16_lossy(&text[..end]))
}

fn privacy(capability: &str) -> LinkPermission {
    let key = format!(
        r"SOFTWARE\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\{capability}"
    );
    let device = consent_value(HKEY_LOCAL_MACHINE, &key);
    let user = consent_value(HKEY_CURRENT_USER, &key);
    let desktop_apps = consent_value(HKEY_CURRENT_USER, &format!(r"{key}\NonPackaged"));
    consent_permission(Consent {
        device: device.as_deref(),
        user: user.as_deref(),
        desktop_apps: desktop_apps.as_deref(),
    })
}

fn list() -> Result<Vec<CameraInfo>, LinkFailure> {
    let (reply, answer) = mpsc::channel();
    thread::Builder::new()
        .name("nsh-camera-list".to_owned())
        .spawn(move || {
            let found = match Runtime::start() {
                Ok(_runtime) => media::camera_list().map_err(|e| failure_from_hresult(e.code().0)),
                Err(_) => Err(LinkFailure::Unavailable),
            };
            let _ = reply.send(found);
        })
        .map_err(|_| LinkFailure::Failed(0))?;
    answer
        .recv_timeout(Duration::from_secs(10))
        .unwrap_or(Err(LinkFailure::Failed(TIMED_OUT)))
}

#[derive(Default)]
pub struct MediaLink {
    device: Mutex<Option<Sender<Message>>>,
}

impl MediaLink {
    fn device(&self) -> MutexGuard<'_, Option<Sender<Message>>> {
        self.device.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn ask<T>(
        &self,
        wait: Duration,
        command: impl FnOnce(Reply<T>) -> Command,
    ) -> Result<T, LinkFailure> {
        let sender = self.device().clone().ok_or(LinkFailure::Unavailable)?;
        let (reply, answer) = mpsc::channel();
        sender
            .send(Message::Command(command(reply)))
            .map_err(|_| LinkFailure::Missing)?;
        match answer.recv_timeout(wait) {
            Ok(result) => result,
            Err(RecvTimeoutError::Timeout) => Err(LinkFailure::Failed(TIMED_OUT)),
            Err(RecvTimeoutError::Disconnected) => Err(LinkFailure::Missing),
        }
    }
}

impl Drop for MediaLink {
    fn drop(&mut self) {
        if let Some(sender) = self.device().take() {
            let (reply, _) = mpsc::channel();
            let _ = sender.send(Message::Command(Command::Close(reply)));
        }
    }
}

impl WindowsLink for MediaLink {
    fn session(_link: &Arc<Self>) -> Arc<Self> {
        Arc::new(Self::default())
    }

    fn permission_probe(&self) -> LinkPermission {
        privacy("webcam")
    }

    fn request_permission(&self) -> LinkPermission {
        privacy("webcam")
    }

    fn mic_permission_probe(&self) -> LinkPermission {
        privacy("microphone")
    }

    fn device_list(&self) -> Result<Vec<CameraInfo>, LinkFailure> {
        list()
    }

    fn open_device(&self, id: &CameraId) -> Result<(), LinkFailure> {
        if privacy("webcam") != LinkPermission::Granted {
            return Err(LinkFailure::Denied);
        }
        let sender = device::open(id.0.clone())?;
        *self.device() = Some(sender);
        Ok(())
    }

    fn capture_photo(&self, options: &PhotoOptions) -> Result<Photo, LinkFailure> {
        let options = options.clone();
        self.ask(Duration::from_secs(12), |reply| {
            Command::Photo(options, reply)
        })
    }

    fn start_preview(&self) -> Result<(), LinkFailure> {
        self.ask(Duration::from_secs(5), Command::Check)
    }

    fn next_frame(&self) -> Result<Frame, LinkFailure> {
        self.ask(Duration::from_secs(3), Command::NextFrame)
    }

    fn start_recording(&self, options: &RecordingOptions) -> Result<(), LinkFailure> {
        let options = options.clone();
        self.ask(Duration::from_secs(15), |reply| {
            Command::Record(options, reply)
        })
    }

    fn recording_orientation(&self) -> Orientation {
        Orientation::PortraitUp
    }

    fn stop_recording(&self) -> Result<Recording, LinkFailure> {
        self.ask(Duration::from_secs(30), Command::Stop)
    }

    fn cancel_recording(&self) -> Result<(), LinkFailure> {
        self.ask(Duration::from_secs(10), Command::Cancel)
    }

    fn close_device(&self) -> Result<(), LinkFailure> {
        let closed = self.ask(Duration::from_secs(10), Command::Close);
        self.device().take();
        closed
    }
}
