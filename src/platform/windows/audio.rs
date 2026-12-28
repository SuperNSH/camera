use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Sender},
    },
    thread::{self, JoinHandle},
    time::Duration,
};

use windows::Win32::{
    Media::Audio::{
        AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM,
        AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, IAudioCaptureClient, IAudioClient,
        IMMDeviceEnumerator, MMDeviceEnumerator, WAVE_FORMAT_PCM, WAVEFORMATEX, eCapture, eConsole,
    },
    System::Com::{
        CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
    },
};

use super::{
    LinkFailure,
    device::Message,
    logic::{TIMED_OUT, failure_from_hresult},
    writer::{BLOCK_ALIGN, CHANNELS, SAMPLE_RATE},
};

pub struct Microphone {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Drop for Microphone {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn audio_failure(error: &windows::core::Error) -> LinkFailure {
    match failure_from_hresult(error.code().0) {
        LinkFailure::Denied => LinkFailure::AudioPermission,
        other => other,
    }
}

struct Capture {
    client: IAudioClient,
    reader: IAudioCaptureClient,
}

impl Capture {
    fn open() -> windows::core::Result<Self> {
        let format = WAVEFORMATEX {
            wFormatTag: WAVE_FORMAT_PCM as u16,
            nChannels: CHANNELS as u16,
            nSamplesPerSec: SAMPLE_RATE,
            nAvgBytesPerSec: SAMPLE_RATE * BLOCK_ALIGN,
            nBlockAlign: BLOCK_ALIGN as u16,
            wBitsPerSample: 16,
            cbSize: 0,
        };
        // SAFETY: COM calls on an initialised thread; `format` outlives Initialize.
        unsafe {
            let devices: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let device = devices.GetDefaultAudioEndpoint(eCapture, eConsole)?;
            let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
            client.Initialize(
                AUDCLNT_SHAREMODE_SHARED,
                AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
                10_000_000,
                0,
                &format,
                None,
            )?;
            let reader: IAudioCaptureClient = client.GetService()?;
            client.Start()?;
            Ok(Self { client, reader })
        }
    }

    fn drain(&self, events: &Sender<Message>) -> windows::core::Result<()> {
        // SAFETY: each GetBuffer is released before the next, and the slice stays inside the packet.
        unsafe {
            while self.reader.GetNextPacketSize()? > 0 {
                let mut data = std::ptr::null_mut();
                let mut frames = 0;
                let mut flags = 0;
                self.reader
                    .GetBuffer(&mut data, &mut frames, &mut flags, None, None)?;
                let length = frames as usize * BLOCK_ALIGN as usize;
                let pcm = if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 {
                    vec![0; length]
                } else {
                    std::slice::from_raw_parts(data, length).to_vec()
                };
                self.reader.ReleaseBuffer(frames)?;
                let _ = events.send(Message::Audio(Ok(pcm)));
            }
        }
        Ok(())
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        // SAFETY: stopping a started audio client.
        let _ = unsafe { self.client.Stop() };
    }
}

fn run(events: Sender<Message>, stop: &AtomicBool, ready: &Sender<Result<(), LinkFailure>>) {
    let capture = match Capture::open() {
        Ok(capture) => capture,
        Err(error) => {
            let _ = ready.send(Err(audio_failure(&error)));
            return;
        }
    };
    let _ = ready.send(Ok(()));
    while !stop.load(Ordering::SeqCst) {
        thread::sleep(Duration::from_millis(10));
        if let Err(error) = capture.drain(&events) {
            let _ = events.send(Message::Audio(Err(audio_failure(&error))));
            return;
        }
    }
}

pub fn start(events: Sender<Message>) -> Result<Microphone, LinkFailure> {
    let stop = Arc::new(AtomicBool::new(false));
    let (ready, opened) = mpsc::channel();
    let flag = Arc::clone(&stop);
    let thread = thread::Builder::new()
        .name("nsh-camera-microphone".to_owned())
        .spawn(move || {
            // SAFETY: balanced below on this thread.
            if unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_err() {
                return;
            }
            run(events, &flag, &ready);
            // SAFETY: pairs the successful CoInitializeEx.
            unsafe { CoUninitialize() };
        })
        .map_err(|_| LinkFailure::Failed(0))?;
    match opened.recv_timeout(Duration::from_secs(5)) {
        Ok(Ok(())) => Ok(Microphone {
            stop,
            thread: Some(thread),
        }),
        Ok(Err(failure)) => Err(failure),
        Err(_) => {
            stop.store(true, Ordering::SeqCst);
            Err(LinkFailure::Failed(TIMED_OUT))
        }
    }
}
