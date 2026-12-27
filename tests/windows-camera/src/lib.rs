#![cfg(windows)]

use std::{
    ffi::c_void,
    sync::{Mutex, MutexGuard, PoisonError},
    thread,
    time::{Duration, Instant},
};

use windows::{
    Win32::{
        Foundation::{
            CLASS_E_CLASSNOTAVAILABLE, CLASS_E_NOAGGREGATION, E_POINTER, ERROR_SET_NOT_FOUND,
            S_FALSE, S_OK,
        },
        Media::{
            KernelStreaming::{
                IKsControl, IKsControl_Impl, KSCAMERAPROFILE_Legacy, KSIDENTIFIER,
                PINNAME_VIDEO_CAPTURE,
            },
            MediaFoundation::*,
        },
        System::Com::{IClassFactory, IClassFactory_Impl, StructuredStorage::PROPVARIANT},
    },
    core::{
        BOOL, ComObject, GUID, HRESULT, IUnknown, Interface, PCWSTR, PWSTR, Ref, Result, implement,
        w,
    },
};

pub const CLSID: GUID = GUID::from_u128(0x5b0f1c2e_7a4d_4e0b_9a51_3c6e2d7f8a10);
const SIZES: [(u32, u32); 2] = [(1280, 720), (640, 480)];
const FRAME_TICKS: i64 = 333_333;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn shut_down() -> windows::core::Error {
    MF_E_SHUTDOWN.into()
}

fn store() -> Result<IMFAttributes> {
    let mut attributes = None;
    // SAFETY: valid out pointer.
    unsafe { MFCreateAttributes(&mut attributes, 8) }?;
    attributes.ok_or_else(shut_down)
}

fn video_type(width: u32, height: u32) -> Result<IMFMediaType> {
    let pack = |high: u32, low: u32| (u64::from(high) << 32) | u64::from(low);
    // SAFETY: setters with valid static GUID pointers.
    unsafe {
        let kind = MFCreateMediaType()?;
        kind.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        kind.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)?;
        kind.SetUINT64(&MF_MT_FRAME_SIZE, pack(width, height))?;
        kind.SetUINT64(&MF_MT_FRAME_RATE, pack(30, 1))?;
        kind.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack(1, 1))?;
        kind.SetUINT32(&MF_MT_DEFAULT_STRIDE, width * 4)?;
        kind.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
        kind.SetUINT32(&MF_MT_ALL_SAMPLES_INDEPENDENT, 1)?;
        kind.SetUINT32(&MF_MT_AVG_BITRATE, width * height * 4 * 8 * 30)?;
        Ok(kind)
    }
}

fn stream_attributes(target: &IMFAttributes) -> Result<()> {
    // SAFETY: setters with valid static GUID pointers.
    unsafe {
        target.SetGUID(&MF_DEVICESTREAM_STREAM_CATEGORY, &PINNAME_VIDEO_CAPTURE)?;
        target.SetUINT32(&MF_DEVICESTREAM_STREAM_ID, 0)?;
        target.SetUINT32(&MF_DEVICESTREAM_FRAMESERVER_SHARED, 1)?;
        target.SetUINT32(
            &MF_DEVICESTREAM_ATTRIBUTE_FRAMESOURCE_TYPES,
            MFFrameSourceTypes_Color.0 as u32,
        )
    }
}

fn no_property() -> Result<()> {
    Err(HRESULT::from_win32(ERROR_SET_NOT_FOUND.0).into())
}

struct StreamState {
    queue: Option<IMFMediaEventQueue>,
    source: Option<IMFMediaSource>,
    state: MF_STREAM_STATE,
    size: (u32, u32),
    next: Instant,
}

#[implement(IMFMediaStream2, IKsControl)]
struct Stream {
    descriptor: IMFStreamDescriptor,
    state: Mutex<StreamState>,
}

impl Stream {
    fn queue(&self) -> Result<IMFMediaEventQueue> {
        lock(&self.state).queue.clone().ok_or_else(shut_down)
    }

    fn announce(&self, event: MF_EVENT_TYPE) -> Result<()> {
        // SAFETY: a live queue and a null extended type.
        unsafe {
            self.queue()?.QueueEventParamVar(
                event.0 as u32,
                &GUID::zeroed(),
                S_OK,
                &PROPVARIANT::default(),
            )
        }
    }

    fn run(&self, size: Option<(u32, u32)>) -> Result<()> {
        {
            let mut state = lock(&self.state);
            state.state = MF_STREAM_STATE_RUNNING;
            if let Some(size) = size {
                state.size = size;
            }
        }
        self.announce(MEStreamStarted)
    }

    fn halt(&self) -> Result<()> {
        lock(&self.state).state = MF_STREAM_STATE_STOPPED;
        self.announce(MEStreamStopped)
    }

    fn shutdown(&self) {
        let mut state = lock(&self.state);
        if let Some(queue) = state.queue.take() {
            // SAFETY: shutting down an owned queue.
            let _ = unsafe { queue.Shutdown() };
        }
        state.source = None;
    }
}

impl IMFMediaEventGenerator_Impl for Stream_Impl {
    fn GetEvent(&self, flags: MEDIA_EVENT_GENERATOR_GET_EVENT_FLAGS) -> Result<IMFMediaEvent> {
        // SAFETY: a live queue.
        unsafe { self.queue()?.GetEvent(flags.0) }
    }

    fn BeginGetEvent(&self, callback: Ref<IMFAsyncCallback>, state: Ref<IUnknown>) -> Result<()> {
        // SAFETY: a live queue and borrowed interfaces.
        unsafe {
            self.queue()?
                .BeginGetEvent(callback.as_ref(), state.as_ref())
        }
    }

    fn EndGetEvent(&self, result: Ref<IMFAsyncResult>) -> Result<IMFMediaEvent> {
        // SAFETY: a live queue and a borrowed result.
        unsafe { self.queue()?.EndGetEvent(result.as_ref()) }
    }

    fn QueueEvent(
        &self,
        event: u32,
        extended: *const GUID,
        status: HRESULT,
        value: *const PROPVARIANT,
    ) -> Result<()> {
        // SAFETY: the pointers come straight from the caller.
        unsafe {
            self.queue()?
                .QueueEventParamVar(event, extended, status, value)
        }
    }
}

impl IMFMediaStream_Impl for Stream_Impl {
    fn GetMediaSource(&self) -> Result<IMFMediaSource> {
        lock(&self.state).source.clone().ok_or_else(shut_down)
    }

    fn GetStreamDescriptor(&self) -> Result<IMFStreamDescriptor> {
        Ok(self.descriptor.clone())
    }

    fn RequestSample(&self, token: Ref<IUnknown>) -> Result<()> {
        let queue = self.queue()?;
        let (width, height, due) = {
            let mut state = lock(&self.state);
            let due = state.next.max(Instant::now());
            state.next = due + Duration::from_millis(33);
            (state.size.0, state.size.1, due)
        };
        thread::sleep(due.saturating_duration_since(Instant::now()));
        let length = width * height * 4;
        // SAFETY: the buffer holds `length` bytes and is filled inside that range while locked.
        unsafe {
            let buffer = MFCreateMemoryBuffer(length)?;
            let mut data = std::ptr::null_mut();
            buffer.Lock(&mut data, None, None)?;
            let pixels = std::slice::from_raw_parts_mut(data, length as usize);
            let half = pixels.len() / 2;
            for (index, pixel) in pixels.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let red = index * 4 < half;
                pixel.copy_from_slice(if red {
                    &[0, 0, 255, 255]
                } else {
                    &[255, 0, 0, 255]
                });
            }
            buffer.Unlock()?;
            buffer.SetCurrentLength(length)?;
            let sample = MFCreateSample()?;
            sample.AddBuffer(&buffer)?;
            sample.SetSampleTime(MFGetSystemTime())?;
            sample.SetSampleDuration(FRAME_TICKS)?;
            if let Some(token) = token.as_ref() {
                sample.SetUnknown(&MFSampleExtension_Token, token)?;
            }
            queue.QueueEventParamUnk(MEMediaSample.0 as u32, &GUID::zeroed(), S_OK, &sample)
        }
    }
}

impl IMFMediaStream2_Impl for Stream_Impl {
    fn SetStreamState(&self, value: MF_STREAM_STATE) -> Result<()> {
        if value == MF_STREAM_STATE_RUNNING {
            self.run(None)
        } else if value == MF_STREAM_STATE_STOPPED {
            self.halt()
        } else {
            lock(&self.state).state = value;
            Ok(())
        }
    }

    fn GetStreamState(&self) -> Result<MF_STREAM_STATE> {
        Ok(lock(&self.state).state)
    }
}

impl IKsControl_Impl for Stream_Impl {
    fn KsProperty(
        &self,
        _: *const KSIDENTIFIER,
        _: u32,
        _: *mut c_void,
        _: u32,
        _: *mut u32,
    ) -> Result<()> {
        no_property()
    }

    fn KsMethod(
        &self,
        _: *const KSIDENTIFIER,
        _: u32,
        _: *mut c_void,
        _: u32,
        _: *mut u32,
    ) -> Result<()> {
        no_property()
    }

    fn KsEvent(
        &self,
        _: *const KSIDENTIFIER,
        _: u32,
        _: *mut c_void,
        _: u32,
        _: *mut u32,
    ) -> Result<()> {
        no_property()
    }
}

struct SourceState {
    queue: Option<IMFMediaEventQueue>,
    stream: Option<ComObject<Stream>>,
    announced: bool,
}

#[implement(IMFMediaSourceEx, IMFGetService, IKsControl)]
struct Source {
    attributes: IMFAttributes,
    stream_attributes: IMFAttributes,
    descriptor: IMFPresentationDescriptor,
    state: Mutex<SourceState>,
}

impl Source {
    fn create(attributes: &IMFAttributes) -> Result<IMFMediaSourceEx> {
        let own = store()?;
        // SAFETY: copying between two live stores.
        unsafe { attributes.CopyAllItems(&own) }?;
        // SAFETY: sensor profile creation with static GUIDs and filter strings.
        unsafe {
            let profiles = MFCreateSensorProfileCollection()?;
            let legacy = MFCreateSensorProfile(&KSCAMERAPROFILE_Legacy, 0, PCWSTR::null())?;
            legacy.AddProfileFilter(0, w!("((RES==;FRT<=30,1;SUT==))"))?;
            profiles.AddProfile(&legacy)?;
            own.SetUnknown(&MF_DEVICEMFT_SENSORPROFILE_COLLECTION, &profiles)?;
        }

        let types = SIZES
            .iter()
            .map(|&(width, height)| video_type(width, height).map(Some))
            .collect::<Result<Vec<_>>>()?;
        // SAFETY: the types are fully formed.
        let stream_descriptor = unsafe { MFCreateStreamDescriptor(0, &types) }?;
        // SAFETY: selecting the first type of the new descriptor.
        unsafe {
            let handler = stream_descriptor.GetMediaTypeHandler()?;
            handler.SetCurrentMediaType(types[0].as_ref())?;
        }
        stream_attributes(&stream_descriptor.cast()?)?;
        // SAFETY: one live descriptor.
        let descriptor =
            unsafe { MFCreatePresentationDescriptor(Some(&[Some(stream_descriptor.clone())])) }?;
        let shared = store()?;
        stream_attributes(&shared)?;

        // SAFETY: plain queue creation.
        let (queue, stream_queue) = unsafe { (MFCreateEventQueue()?, MFCreateEventQueue()?) };
        let stream = ComObject::new(Stream {
            descriptor: stream_descriptor,
            state: Mutex::new(StreamState {
                queue: Some(stream_queue),
                source: None,
                state: MF_STREAM_STATE_STOPPED,
                size: SIZES[0],
                next: Instant::now(),
            }),
        });
        let source = ComObject::new(Source {
            attributes: own,
            stream_attributes: shared,
            descriptor,
            state: Mutex::new(SourceState {
                queue: Some(queue),
                stream: Some(stream.clone()),
                announced: false,
            }),
        });
        let source: IMFMediaSourceEx = source.to_interface();
        lock(&stream.state).source = Some(source.cast()?);
        Ok(source)
    }

    fn queue(&self) -> Result<IMFMediaEventQueue> {
        lock(&self.state).queue.clone().ok_or_else(shut_down)
    }

    fn stream(&self) -> Result<ComObject<Stream>> {
        lock(&self.state).stream.clone().ok_or_else(shut_down)
    }

    fn announce(&self, event: MF_EVENT_TYPE) -> Result<()> {
        // SAFETY: MFGetSystemTime has no preconditions.
        let now = PROPVARIANT::from(unsafe { MFGetSystemTime() });
        // SAFETY: a live queue, a null extended type and a live value.
        unsafe {
            self.queue()?
                .QueueEventParamVar(event.0 as u32, &GUID::zeroed(), S_OK, &now)
        }
    }
}

impl IMFMediaEventGenerator_Impl for Source_Impl {
    fn GetEvent(&self, flags: MEDIA_EVENT_GENERATOR_GET_EVENT_FLAGS) -> Result<IMFMediaEvent> {
        // SAFETY: a live queue.
        unsafe { self.queue()?.GetEvent(flags.0) }
    }

    fn BeginGetEvent(&self, callback: Ref<IMFAsyncCallback>, state: Ref<IUnknown>) -> Result<()> {
        // SAFETY: a live queue and borrowed interfaces.
        unsafe {
            self.queue()?
                .BeginGetEvent(callback.as_ref(), state.as_ref())
        }
    }

    fn EndGetEvent(&self, result: Ref<IMFAsyncResult>) -> Result<IMFMediaEvent> {
        // SAFETY: a live queue and a borrowed result.
        unsafe { self.queue()?.EndGetEvent(result.as_ref()) }
    }

    fn QueueEvent(
        &self,
        event: u32,
        extended: *const GUID,
        status: HRESULT,
        value: *const PROPVARIANT,
    ) -> Result<()> {
        // SAFETY: the pointers come straight from the caller.
        unsafe {
            self.queue()?
                .QueueEventParamVar(event, extended, status, value)
        }
    }
}

impl IMFMediaSource_Impl for Source_Impl {
    fn GetCharacteristics(&self) -> Result<u32> {
        Ok(MFMEDIASOURCE_IS_LIVE.0 as u32)
    }

    fn CreatePresentationDescriptor(&self) -> Result<IMFPresentationDescriptor> {
        self.queue()?;
        // SAFETY: cloning a live descriptor.
        unsafe { self.descriptor.Clone() }
    }

    fn Start(
        &self,
        presentation: Ref<IMFPresentationDescriptor>,
        _format: *const GUID,
        _position: *const PROPVARIANT,
    ) -> Result<()> {
        let presentation = presentation.ok()?;
        let stream = self.stream()?;
        let mut selected = BOOL(0);
        let mut chosen = None;
        // SAFETY: the descriptor has exactly one stream.
        unsafe { presentation.GetStreamDescriptorByIndex(0, &mut selected, &mut chosen) }?;
        if selected.as_bool() {
            // SAFETY: index 0 exists.
            unsafe { self.descriptor.SelectStream(0) }?;
            let event = {
                let mut state = lock(&self.state);
                let seen = std::mem::replace(&mut state.announced, true);
                if seen { MEUpdatedStream } else { MENewStream }
            };
            let unknown: IUnknown = stream.to_interface();
            // SAFETY: a live queue and stream.
            unsafe {
                self.queue()?
                    .QueueEventParamUnk(event.0 as u32, &GUID::zeroed(), S_OK, &unknown)
            }?;
            let chosen = chosen.ok_or_else(shut_down)?;
            // SAFETY: the chosen descriptor carries a current type.
            let size = unsafe {
                chosen
                    .GetMediaTypeHandler()?
                    .GetCurrentMediaType()?
                    .GetUINT64(&MF_MT_FRAME_SIZE)?
            };
            stream.run(Some(((size >> 32) as u32, size as u32)))?;
        } else {
            // SAFETY: index 0 exists.
            unsafe { self.descriptor.DeselectStream(0) }?;
            stream.halt()?;
        }
        self.announce(MESourceStarted)
    }

    fn Stop(&self) -> Result<()> {
        self.stream()?.halt()?;
        // SAFETY: index 0 exists.
        unsafe { self.descriptor.DeselectStream(0) }?;
        self.announce(MESourceStopped)
    }

    fn Pause(&self) -> Result<()> {
        Err(MF_E_INVALID_STATE_TRANSITION.into())
    }

    fn Shutdown(&self) -> Result<()> {
        let (queue, stream) = {
            let mut state = lock(&self.state);
            (state.queue.take(), state.stream.take())
        };
        if let Some(stream) = stream {
            stream.shutdown();
        }
        if let Some(queue) = queue {
            // SAFETY: shutting down an owned queue.
            unsafe { queue.Shutdown() }?;
        }
        Ok(())
    }
}

impl IMFMediaSourceEx_Impl for Source_Impl {
    fn GetSourceAttributes(&self) -> Result<IMFAttributes> {
        Ok(self.attributes.clone())
    }

    fn GetStreamAttributes(&self, _stream: u32) -> Result<IMFAttributes> {
        Ok(self.stream_attributes.clone())
    }

    fn SetD3DManager(&self, _manager: Ref<IUnknown>) -> Result<()> {
        Ok(())
    }
}

impl IMFGetService_Impl for Source_Impl {
    fn GetService(&self, _: *const GUID, _: *const GUID, _: *mut *mut c_void) -> Result<()> {
        Err(MF_E_UNSUPPORTED_SERVICE.into())
    }
}

impl IKsControl_Impl for Source_Impl {
    fn KsProperty(
        &self,
        _: *const KSIDENTIFIER,
        _: u32,
        _: *mut c_void,
        _: u32,
        _: *mut u32,
    ) -> Result<()> {
        no_property()
    }

    fn KsMethod(
        &self,
        _: *const KSIDENTIFIER,
        _: u32,
        _: *mut c_void,
        _: u32,
        _: *mut u32,
    ) -> Result<()> {
        no_property()
    }

    fn KsEvent(
        &self,
        _: *const KSIDENTIFIER,
        _: u32,
        _: *mut c_void,
        _: u32,
        _: *mut u32,
    ) -> Result<()> {
        no_property()
    }
}

#[implement(IMFActivate)]
struct Activator {
    store: IMFAttributes,
    source: Mutex<Option<IMFMediaSourceEx>>,
}

impl Activator {
    fn create() -> Result<IMFActivate> {
        let store = store()?;
        // SAFETY: setters with valid static GUID pointers.
        unsafe {
            store.SetUINT32(&MF_VIRTUALCAMERA_PROVIDE_ASSOCIATED_CAMERA_SOURCES, 1)?;
            store.SetGUID(&MFT_TRANSFORM_CLSID_Attribute, &CLSID)?;
        }
        Ok(Activator {
            store,
            source: Mutex::new(None),
        }
        .into())
    }
}

impl IMFActivate_Impl for Activator_Impl {
    fn ActivateObject(&self, iid: *const GUID, object: *mut *mut c_void) -> Result<()> {
        let mut source = lock(&self.source);
        if source.is_none() {
            *source = Some(Source::create(&self.store)?);
        }
        let source = source.as_ref().ok_or_else(shut_down)?;
        // SAFETY: the caller supplies a valid interface id and out pointer.
        unsafe { source.query(iid, object) }.ok()
    }

    fn ShutdownObject(&self) -> Result<()> {
        Ok(())
    }

    fn DetachObject(&self) -> Result<()> {
        lock(&self.source).take();
        Ok(())
    }
}

macro_rules! forward {
    ($self:ident, $method:ident $(, $argument:expr)*) => {
        // SAFETY: the arguments are passed through unchanged to a real attribute store.
        unsafe {
            (Interface::vtable(&$self.store).$method)(Interface::as_raw(&$self.store) $(, $argument)*)
                .ok()
        }
    };
}

impl IMFAttributes_Impl for Activator_Impl {
    fn GetItem(&self, key: *const GUID, value: *mut PROPVARIANT) -> Result<()> {
        forward!(self, GetItem, key, value)
    }

    fn GetItemType(&self, key: *const GUID) -> Result<MF_ATTRIBUTE_TYPE> {
        // SAFETY: forwarded to a real attribute store.
        unsafe { self.store.GetItemType(key) }
    }

    fn CompareItem(&self, key: *const GUID, value: *const PROPVARIANT) -> Result<BOOL> {
        let mut same = BOOL(0);
        forward!(self, CompareItem, key, value, &mut same)?;
        Ok(same)
    }

    fn Compare(&self, theirs: Ref<IMFAttributes>, how: MF_ATTRIBUTES_MATCH_TYPE) -> Result<BOOL> {
        let theirs = theirs
            .as_ref()
            .map_or(std::ptr::null_mut(), Interface::as_raw);
        let mut same = BOOL(0);
        forward!(self, Compare, theirs, how, &mut same)?;
        Ok(same)
    }

    fn GetUINT32(&self, key: *const GUID) -> Result<u32> {
        // SAFETY: forwarded to a real attribute store.
        unsafe { self.store.GetUINT32(key) }
    }

    fn GetUINT64(&self, key: *const GUID) -> Result<u64> {
        // SAFETY: forwarded to a real attribute store.
        unsafe { self.store.GetUINT64(key) }
    }

    fn GetDouble(&self, key: *const GUID) -> Result<f64> {
        // SAFETY: forwarded to a real attribute store.
        unsafe { self.store.GetDouble(key) }
    }

    fn GetGUID(&self, key: *const GUID) -> Result<GUID> {
        // SAFETY: forwarded to a real attribute store.
        unsafe { self.store.GetGUID(key) }
    }

    fn GetStringLength(&self, key: *const GUID) -> Result<u32> {
        // SAFETY: forwarded to a real attribute store.
        unsafe { self.store.GetStringLength(key) }
    }

    fn GetString(&self, key: *const GUID, value: PWSTR, size: u32, length: *mut u32) -> Result<()> {
        forward!(self, GetString, key, value, size, length)
    }

    fn GetAllocatedString(
        &self,
        key: *const GUID,
        value: *mut PWSTR,
        length: *mut u32,
    ) -> Result<()> {
        forward!(self, GetAllocatedString, key, value, length)
    }

    fn GetBlobSize(&self, key: *const GUID) -> Result<u32> {
        // SAFETY: forwarded to a real attribute store.
        unsafe { self.store.GetBlobSize(key) }
    }

    fn GetBlob(&self, key: *const GUID, buffer: *mut u8, size: u32, used: *mut u32) -> Result<()> {
        forward!(self, GetBlob, key, buffer, size, used)
    }

    fn GetAllocatedBlob(
        &self,
        key: *const GUID,
        buffer: *mut *mut u8,
        size: *mut u32,
    ) -> Result<()> {
        forward!(self, GetAllocatedBlob, key, buffer, size)
    }

    fn GetUnknown(
        &self,
        key: *const GUID,
        iid: *const GUID,
        object: *mut *mut c_void,
    ) -> Result<()> {
        forward!(self, GetUnknown, key, iid, object)
    }

    fn SetItem(&self, key: *const GUID, value: *const PROPVARIANT) -> Result<()> {
        forward!(self, SetItem, key, value)
    }

    fn DeleteItem(&self, key: *const GUID) -> Result<()> {
        forward!(self, DeleteItem, key)
    }

    fn DeleteAllItems(&self) -> Result<()> {
        forward!(self, DeleteAllItems)
    }

    fn SetUINT32(&self, key: *const GUID, value: u32) -> Result<()> {
        forward!(self, SetUINT32, key, value)
    }

    fn SetUINT64(&self, key: *const GUID, value: u64) -> Result<()> {
        forward!(self, SetUINT64, key, value)
    }

    fn SetDouble(&self, key: *const GUID, value: f64) -> Result<()> {
        forward!(self, SetDouble, key, value)
    }

    fn SetGUID(&self, key: *const GUID, value: *const GUID) -> Result<()> {
        forward!(self, SetGUID, key, value)
    }

    fn SetString(&self, key: *const GUID, value: &PCWSTR) -> Result<()> {
        forward!(self, SetString, key, *value)
    }

    fn SetBlob(&self, key: *const GUID, buffer: *const u8, size: u32) -> Result<()> {
        forward!(self, SetBlob, key, buffer, size)
    }

    fn SetUnknown(&self, key: *const GUID, value: Ref<IUnknown>) -> Result<()> {
        let value = value
            .as_ref()
            .map_or(std::ptr::null_mut(), Interface::as_raw);
        forward!(self, SetUnknown, key, value)
    }

    fn LockStore(&self) -> Result<()> {
        forward!(self, LockStore)
    }

    fn UnlockStore(&self) -> Result<()> {
        forward!(self, UnlockStore)
    }

    fn GetCount(&self) -> Result<u32> {
        // SAFETY: forwarded to a real attribute store.
        unsafe { self.store.GetCount() }
    }

    fn GetItemByIndex(&self, index: u32, key: *mut GUID, value: *mut PROPVARIANT) -> Result<()> {
        forward!(self, GetItemByIndex, index, key, value)
    }

    fn CopyAllItems(&self, target: Ref<IMFAttributes>) -> Result<()> {
        let target = target
            .as_ref()
            .map_or(std::ptr::null_mut(), Interface::as_raw);
        forward!(self, CopyAllItems, target)
    }
}

#[implement(IClassFactory)]
struct Factory;

impl IClassFactory_Impl for Factory_Impl {
    fn CreateInstance(
        &self,
        outer: Ref<IUnknown>,
        iid: *const GUID,
        object: *mut *mut c_void,
    ) -> Result<()> {
        if !outer.is_null() {
            return Err(CLASS_E_NOAGGREGATION.into());
        }
        // SAFETY: the caller supplies a valid interface id and out pointer.
        unsafe { Activator::create()?.query(iid, object) }.ok()
    }

    fn LockServer(&self, _lock: BOOL) -> Result<()> {
        Ok(())
    }
}

#[unsafe(no_mangle)]
extern "system" fn DllGetClassObject(
    class: *const GUID,
    iid: *const GUID,
    object: *mut *mut c_void,
) -> HRESULT {
    if class.is_null() || iid.is_null() || object.is_null() {
        return E_POINTER;
    }
    // SAFETY: checked for null above.
    if unsafe { *class } != CLSID {
        return CLASS_E_CLASSNOTAVAILABLE;
    }
    let factory: IClassFactory = Factory.into();
    // SAFETY: checked for null above.
    unsafe { factory.query(iid, object) }
}

#[unsafe(no_mangle)]
extern "system" fn DllCanUnloadNow() -> HRESULT {
    S_FALSE
}
