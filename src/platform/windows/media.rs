use std::{ffi::c_void, ptr};

use windows::{
    Devices::Enumeration::{DeviceClass, DeviceInformation, Panel},
    Win32::{
        Foundation::HGLOBAL,
        Graphics::Imaging::{
            CLSID_WICImagingFactory, GUID_ContainerFormatHeif, GUID_ContainerFormatJpeg,
            GUID_WICPixelFormat24bppBGR, IWICBitmapFrameEncode, IWICImagingFactory,
            WICBitmapEncoderNoCache,
        },
        Media::MediaFoundation::{
            IMFActivate, IMFAttributes, IMFMediaType, MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME,
            MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE, MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID,
            MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_SYMBOLIC_LINK, MF_MT_MAJOR_TYPE,
            MF_MT_SUBTYPE, MF_VERSION, MFCreateAttributes, MFCreateMediaType, MFEnumDeviceSources,
            MFSTARTUP_LITE, MFShutdown, MFStartup,
        },
        System::Com::{
            CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
            CoTaskMemFree, CoUninitialize, STREAM_SEEK_END, STREAM_SEEK_SET,
            StructuredStorage::{CreateStreamOnHGlobal, IPropertyBag2},
        },
    },
    core::{GUID, PWSTR, Result},
};

use super::logic::same_device;
use crate::options::{CameraId, CameraInfo, CameraPosition};

pub struct Runtime;

impl Runtime {
    pub fn start() -> Result<Self> {
        // SAFETY: balanced by CoUninitialize in Drop on the thread that owns this value.
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.ok()?;
        // SAFETY: balanced by MFShutdown in Drop.
        if let Err(error) = unsafe { MFStartup(MF_VERSION, MFSTARTUP_LITE) } {
            // SAFETY: pairs the successful CoInitializeEx above.
            unsafe { CoUninitialize() };
            return Err(error);
        }
        Ok(Self)
    }
}

impl Drop for Runtime {
    fn drop(&mut self) {
        // SAFETY: pairs the successful MFStartup and CoInitializeEx in start().
        unsafe {
            let _ = MFShutdown();
            CoUninitialize();
        }
    }
}

pub fn attributes(size: u32) -> Result<IMFAttributes> {
    let mut store = None;
    // SAFETY: the out pointer is a valid Option.
    unsafe { MFCreateAttributes(&mut store, size) }?;
    store.ok_or_else(windows::core::Error::empty)
}

pub fn media_type(major: &GUID, subtype: &GUID) -> Result<IMFMediaType> {
    // SAFETY: plain Media Foundation object creation and setters with valid GUID pointers.
    unsafe {
        let kind = MFCreateMediaType()?;
        kind.SetGUID(&MF_MT_MAJOR_TYPE, major)?;
        kind.SetGUID(&MF_MT_SUBTYPE, subtype)?;
        Ok(kind)
    }
}

pub const fn pack(high: u32, low: u32) -> u64 {
    ((high as u64) << 32) | low as u64
}

pub const fn unpack(value: u64) -> (u32, u32) {
    ((value >> 32) as u32, value as u32)
}

pub struct Source {
    pub id: String,
    pub name: String,
    pub activate: IMFActivate,
}

fn string_of(source: &IMFActivate, key: &GUID) -> Result<String> {
    let mut value = PWSTR::null();
    let mut length = 0;
    // SAFETY: on success the callee allocates a string that is freed below.
    unsafe {
        source.GetAllocatedString(key, &mut value, &mut length)?;
        let text = String::from_utf16_lossy(std::slice::from_raw_parts(value.0, length as usize));
        CoTaskMemFree(Some(value.0 as *const c_void));
        Ok(text)
    }
}

pub fn sources() -> Result<Vec<Source>> {
    let filter = attributes(1)?;
    // SAFETY: both GUID pointers are valid statics.
    unsafe {
        filter.SetGUID(
            &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE,
            &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID,
        )?;
    }
    let mut list: *mut Option<IMFActivate> = ptr::null_mut();
    let mut count = 0;
    // SAFETY: the out pointers are valid; the returned array is released below.
    unsafe { MFEnumDeviceSources(&filter, &mut list, &mut count)? };
    let mut found = Vec::new();
    for index in 0..count as usize {
        // SAFETY: the array holds `count` initialised entries, each read exactly once.
        let Some(activate) = (unsafe { ptr::read(list.add(index)) }) else {
            continue;
        };
        let id = string_of(
            &activate,
            &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_SYMBOLIC_LINK,
        );
        let name = string_of(&activate, &MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME);
        if let Ok(id) = id {
            found.push(Source {
                id,
                name: name.unwrap_or_default(),
                activate,
            });
        }
    }
    // SAFETY: the array itself was allocated with CoTaskMemAlloc by the enumerator.
    unsafe { CoTaskMemFree(Some(list as *const c_void)) };
    Ok(found)
}

fn panels() -> Result<Vec<(String, Panel)>> {
    let found = DeviceInformation::FindAllAsyncDeviceClass(DeviceClass::VideoCapture)?.join()?;
    let mut panels = Vec::new();
    for device in found {
        if let Ok(location) = device.EnclosureLocation() {
            panels.push((device.Id()?.to_string_lossy(), location.Panel()?));
        }
    }
    Ok(panels)
}

pub fn camera_list() -> Result<Vec<CameraInfo>> {
    let found = sources()?;
    let panels = if found.is_empty() {
        Vec::new()
    } else {
        panels().unwrap_or_default()
    };
    Ok(found
        .into_iter()
        .map(|source| {
            let panel = panels
                .iter()
                .find(|(path, _)| same_device(path, &source.id))
                .map(|(_, panel)| *panel);
            CameraInfo {
                position: match panel {
                    Some(Panel::Front) => CameraPosition::Front,
                    Some(Panel::Back) => CameraPosition::Back,
                    _ => CameraPosition::External,
                },
                id: CameraId(source.id),
                name: source.name,
            }
        })
        .collect())
}

pub const JPEG: &str = "image/jpeg";
pub const HEIF: &str = "image/heif";

pub fn still(mime: &str, bgr: &[u8], width: u32, height: u32) -> Result<Vec<u8>> {
    let container = if mime == HEIF {
        GUID_ContainerFormatHeif
    } else {
        GUID_ContainerFormatJpeg
    };
    // SAFETY: WIC calls with valid out pointers; the pixel slice covers height rows of width * 3.
    unsafe {
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let stream = CreateStreamOnHGlobal(HGLOBAL::default(), true)?;
        let encoder = factory.CreateEncoder(&container, ptr::null())?;
        encoder.Initialize(&stream, WICBitmapEncoderNoCache)?;
        let mut frame: Option<IWICBitmapFrameEncode> = None;
        let mut options: Option<IPropertyBag2> = None;
        encoder.CreateNewFrame(&mut frame, &mut options)?;
        let frame = frame.ok_or_else(windows::core::Error::empty)?;
        frame.Initialize(options.as_ref())?;
        frame.SetSize(width, height)?;
        let picture = factory.CreateBitmapFromMemory(
            width,
            height,
            &GUID_WICPixelFormat24bppBGR,
            width * 3,
            bgr,
        )?;
        frame.WriteSource(&picture, ptr::null())?;
        frame.Commit()?;
        encoder.Commit()?;

        let mut size = 0;
        stream.Seek(0, STREAM_SEEK_END, Some(&mut size))?;
        stream.Seek(0, STREAM_SEEK_SET, None)?;
        let mut data = vec![0; usize::try_from(size).map_err(|_| windows::core::Error::empty())?];
        let mut read = 0;
        stream
            .Read(
                data.as_mut_ptr().cast(),
                u32::try_from(data.len()).map_err(|_| windows::core::Error::empty())?,
                Some(&mut read),
            )
            .ok()?;
        data.truncate(read as usize);
        Ok(data)
    }
}

#[cfg(test)]
mod tests {
    use windows::Win32::Graphics::Imaging::WICDecodeMetadataCacheOnDemand;
    use windows::Win32::UI::Shell::SHCreateMemStream;

    use super::*;

    #[test]
    fn a_photo_is_a_jpeg_with_the_right_size_and_colours() {
        let _runtime = Runtime::start().expect("Media Foundation");
        let data = still(JPEG, &[0, 0, 255].repeat(64 * 32), 64, 32).expect("encode");
        assert_eq!(&data[..2], &[0xFF, 0xD8]);
        // SAFETY: decoding the bytes above into a buffer of 64 by 32 BGR pixels.
        unsafe {
            let factory: IWICImagingFactory =
                CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)
                    .expect("factory");
            let stream = SHCreateMemStream(Some(&data)).expect("stream");
            let decoder = factory
                .CreateDecoderFromStream(&stream, ptr::null(), WICDecodeMetadataCacheOnDemand)
                .expect("decoder");
            let frame = decoder.GetFrame(0).expect("frame");
            let (mut width, mut height) = (0, 0);
            frame.GetSize(&mut width, &mut height).expect("size");
            assert_eq!((width, height), (64, 32));
            let mut pixels = vec![0; 64 * 32 * 3];
            frame
                .CopyPixels(ptr::null(), 64 * 3, &mut pixels)
                .expect("pixels");
            let [blue, green, red] = [pixels[0], pixels[1], pixels[2]];
            assert!(red > 240 && green < 16 && blue < 16, "{red},{green},{blue}");
        }
    }
}
