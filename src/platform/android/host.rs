use std::{
    panic::catch_unwind,
    sync::{Mutex, OnceLock, PoisonError},
    time::Duration,
};

use jni::{
    Env, JValue, JavaVM, jni_sig, jni_str,
    objects::{JByteArray, JClass, JObject},
    refs::Global,
};
use nsh::permissions::{self, Permission, PermissionError};

use super::{CameraLink, LinkFailure, LinkPermission, wait::wait, wire};
use crate::options::{
    CameraId, CameraInfo, Frame, Orientation, Photo, PhotoOptions, Recording, RecordingOptions,
};

const DEX: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/classes.dex"));
const BRIDGE: &str = "dev.supernsh.camera.CameraBridge";
const CAMERA: &str = "android.permission.CAMERA";
const MICROPHONE: &str = "android.permission.RECORD_AUDIO";
const ANSWER_WAIT: Duration = Duration::from_secs(60);

impl From<jni::errors::Error> for LinkFailure {
    fn from(_: jni::errors::Error) -> Self {
        LinkFailure::Failed
    }
}

type Class = &'static Global<JClass<'static>>;

fn with_host<T>(
    work: impl FnOnce(&mut Env<'_>, Class, &JObject<'_>) -> Result<T, LinkFailure>,
) -> Result<T, LinkFailure> {
    let context =
        catch_unwind(ndk_context::android_context).map_err(|_| LinkFailure::Unavailable)?;
    // SAFETY: ndk-context holds the process's JavaVM.
    let vm = unsafe { JavaVM::from_raw(context.vm().cast()) };
    vm.attach_current_thread(|env| {
        // SAFETY: a global reference ndk-context keeps for the life of the process.
        let application = unsafe { JObject::from_raw(env, context.context().cast()) };
        let class = bridge(env, &application)?;
        work(env, class, &application)
    })
}

fn bridge(env: &mut Env<'_>, application: &JObject<'_>) -> Result<Class, LinkFailure> {
    static CLASS: OnceLock<Global<JClass<'static>>> = OnceLock::new();
    if let Some(class) = CLASS.get() {
        return Ok(class);
    }
    let bytes = env.byte_array_from_slice(DEX)?;
    let buffer = env
        .call_static_method(
            jni_str!("java/nio/ByteBuffer"),
            jni_str!("wrap"),
            jni_sig!("([B)Ljava/nio/ByteBuffer;"),
            &[JValue::Object(&bytes)],
        )?
        .l()?;
    let parent = env
        .call_method(
            application,
            jni_str!("getClassLoader"),
            jni_sig!("()Ljava/lang/ClassLoader;"),
            &[],
        )?
        .l()?;
    let loader = env.new_object(
        jni_str!("dalvik/system/InMemoryDexClassLoader"),
        jni_sig!("(Ljava/nio/ByteBuffer;Ljava/lang/ClassLoader;)V"),
        &[JValue::Object(&buffer), JValue::Object(&parent)],
    )?;
    let name: JObject<'_> = env.new_string(BRIDGE)?.into();
    let class = env
        .call_method(
            &loader,
            jni_str!("loadClass"),
            jni_sig!("(Ljava/lang/String;)Ljava/lang/Class;"),
            &[JValue::Object(&name)],
        )?
        .l()?;
    let class = env.cast_local::<JClass>(class)?;
    let global = env.new_global_ref(class)?;
    Ok(CLASS.get_or_init(|| global))
}

fn reply(env: &mut Env<'_>, returned: JObject<'_>) -> Result<Vec<u8>, LinkFailure> {
    let array = env.cast_local::<JByteArray>(returned)?;
    let bytes = env.convert_byte_array(&array)?;
    wire::payload(&bytes).map(<[u8]>::to_vec)
}

fn on_main_thread() -> Result<bool, LinkFailure> {
    with_host(|env, class, _| {
        Ok(env
            .call_static_method(class, jni_str!("onMainThread"), jni_sig!("()Z"), &[])?
            .z()?)
    })
}

fn policy_disabled() -> Result<bool, LinkFailure> {
    with_host(|env, class, application| {
        Ok(env
            .call_static_method(
                class,
                jni_str!("policyDisabled"),
                jni_sig!("(Landroid/content/Context;)Z"),
                &[JValue::Object(application)],
            )?
            .z()?)
    })
}

fn refused(permission: &str) -> Result<bool, LinkFailure> {
    with_host(|env, class, application| {
        let name: JObject<'_> = env.new_string(permission)?.into();
        Ok(env
            .call_static_method(
                class,
                jni_str!("refused"),
                jni_sig!("(Landroid/content/Context;Ljava/lang/String;)Z"),
                &[JValue::Object(application), JValue::Object(&name)],
            )?
            .z()?)
    })
}

fn set_refused(permission: &str, refused: bool) -> Result<(), LinkFailure> {
    with_host(|env, class, application| {
        let name: JObject<'_> = env.new_string(permission)?.into();
        env.call_static_method(
            class,
            jni_str!("setRefused"),
            jni_sig!("(Landroid/content/Context;Ljava/lang/String;Z)V"),
            &[
                JValue::Object(application),
                JValue::Object(&name),
                JValue::Bool(refused),
            ],
        )?;
        Ok(())
    })
}

fn unanswered(error: PermissionError) -> LinkPermission {
    match error {
        PermissionError::NotStarted => LinkPermission::Unavailable,
        PermissionError::NoActivity(_) => LinkPermission::NotDetermined,
        _ => LinkPermission::Failed,
    }
}

fn current(permission: &str) -> LinkPermission {
    match permissions::state(permission) {
        Ok(Permission::Granted) => LinkPermission::Granted,
        Ok(Permission::Denied) => LinkPermission::DeclinedPermanently,
        Ok(Permission::Undeclared) => LinkPermission::Restricted,
        Ok(_) if refused(permission) == Ok(true) => LinkPermission::DeclinedOnce,
        Ok(_) => LinkPermission::NotDetermined,
        Err(error) => unanswered(error),
    }
}

fn ask(permission: &str) -> LinkPermission {
    let before = current(permission);
    if !matches!(
        before,
        LinkPermission::NotDetermined | LinkPermission::DeclinedOnce
    ) {
        return before;
    }
    let on_main = match on_main_thread() {
        Ok(on_main) => on_main,
        Err(_) => return LinkPermission::Failed,
    };
    let request = permissions::request(&[permission]);
    if on_main {
        return LinkPermission::NotDetermined;
    }
    let after = match wait(request, ANSWER_WAIT) {
        None => return LinkPermission::NotDetermined,
        Some(Err(error)) => return unanswered(error),
        Some(Ok(states)) => match states.first() {
            Some(Permission::Granted) => LinkPermission::Granted,
            Some(Permission::Denied) => LinkPermission::DeclinedPermanently,
            Some(Permission::Undeclared) => LinkPermission::Restricted,
            Some(_) => LinkPermission::DeclinedOnce,
            None => return LinkPermission::Failed,
        },
    };
    if set_refused(permission, after != LinkPermission::Granted).is_err() {
        return LinkPermission::Failed;
    }
    after
}

fn camera_permission(found: LinkPermission) -> LinkPermission {
    if policy_disabled() == Ok(true) {
        LinkPermission::Restricted
    } else {
        found
    }
}

#[derive(Default)]
pub struct HostLink {
    token: Mutex<Option<u32>>,
    locked: Mutex<Option<Orientation>>,
    shown: Mutex<Option<Orientation>>,
}

impl HostLink {
    pub fn new() -> Self {
        Self::default()
    }

    fn token(&self) -> Result<i32, LinkFailure> {
        self.token
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .map(|token| token as i32)
            .ok_or(LinkFailure::Missing)
    }

    fn session(&self, name: &'static jni::strings::JNIStr) -> Result<Vec<u8>, LinkFailure> {
        let token = self.token()?;
        with_host(|env, class, _| {
            let returned = env
                .call_static_method(class, name, jni_sig!("(I)[B"), &[JValue::Int(token)])?
                .l()?;
            reply(env, returned)
        })
    }
}

impl CameraLink for HostLink {
    fn permission_probe(&self) -> LinkPermission {
        camera_permission(current(CAMERA))
    }

    fn request_permission(&self) -> LinkPermission {
        match camera_permission(current(CAMERA)) {
            LinkPermission::Restricted => LinkPermission::Restricted,
            _ => ask(CAMERA),
        }
    }

    fn mic_permission_probe(&self) -> LinkPermission {
        ask(MICROPHONE)
    }

    fn device_list(&self) -> Result<Vec<CameraInfo>, LinkFailure> {
        with_host(|env, class, application| {
            let returned = env
                .call_static_method(
                    class,
                    jni_str!("devices"),
                    jni_sig!("(Landroid/content/Context;)[B"),
                    &[JValue::Object(application)],
                )?
                .l()?;
            wire::devices(&reply(env, returned)?)
        })
    }

    fn open_device(&self, id: &CameraId) -> Result<(), LinkFailure> {
        let mut held = self.token.lock().unwrap_or_else(PoisonError::into_inner);
        if held.is_some() {
            return Err(LinkFailure::Busy);
        }
        let token = with_host(|env, class, application| {
            let id: JObject<'_> = env.new_string(&id.0)?.into();
            let returned = env
                .call_static_method(
                    class,
                    jni_str!("open"),
                    jni_sig!("(Landroid/content/Context;Ljava/lang/String;)[B"),
                    &[JValue::Object(application), JValue::Object(&id)],
                )?
                .l()?;
            wire::token(&reply(env, returned)?)
        })?;
        *held = Some(token);
        Ok(())
    }

    fn capture_photo(&self, options: &PhotoOptions) -> Result<Photo, LinkFailure> {
        let token = self.token()?;
        let mime = match options.mime {
            Some("image/heif") => "image/heif",
            _ => "image/jpeg",
        };
        let (width, height) = options
            .resolution
            .as_ref()
            .map_or((0, 0), |size| (size.width as i32, size.height as i32));
        with_host(|env, class, _| {
            let returned = env
                .call_static_method(
                    class,
                    jni_str!("photo"),
                    jni_sig!("(IIIZ)[B"),
                    &[
                        JValue::Int(token),
                        JValue::Int(width),
                        JValue::Int(height),
                        JValue::Bool(mime == "image/heif"),
                    ],
                )?
                .l()?;
            wire::photo(&reply(env, returned)?, mime)
        })
    }

    fn start_preview(&self) -> Result<(), LinkFailure> {
        self.session(jni_str!("startPreview")).map(drop)
    }

    fn next_frame(&self) -> Result<Frame, LinkFailure> {
        wire::frame(&self.session(jni_str!("frame"))?)
    }

    fn stop_preview(&self) -> Result<(), LinkFailure> {
        self.session(jni_str!("stopPreview")).map(drop)
    }

    fn start_recording(&self, options: &RecordingOptions) -> Result<(), LinkFailure> {
        let token = self.token()?;
        let (width, height) = options
            .resolution
            .as_ref()
            .map_or((0, 0), |size| (size.width as i32, size.height as i32));
        let fps = i32::try_from(options.fps.unwrap_or(0)).map_err(|_| LinkFailure::Format)?;
        let locked = options.orientation.map_or(-1, wire::orientation_code);
        with_host(|env, class, _| {
            let returned = env
                .call_static_method(
                    class,
                    jni_str!("startRecording"),
                    jni_sig!("(IIIIZI)[B"),
                    &[
                        JValue::Int(token),
                        JValue::Int(width),
                        JValue::Int(height),
                        JValue::Int(fps),
                        JValue::Bool(options.audio),
                        JValue::Int(locked),
                    ],
                )?
                .l()?;
            reply(env, returned).map(drop)
        })?;
        *self.locked.lock().unwrap_or_else(PoisonError::into_inner) = options.orientation;
        *self.shown.lock().unwrap_or_else(PoisonError::into_inner) = options.orientation;
        Ok(())
    }

    fn recording_orientation(&self) -> Orientation {
        if let Some(locked) = *self.locked.lock().unwrap_or_else(PoisonError::into_inner) {
            return locked;
        }
        let found = self
            .session(jni_str!("recordingOrientation"))
            .and_then(|bytes| wire::orientation(*bytes.first().ok_or(LinkFailure::Failed)?));
        let mut shown = self.shown.lock().unwrap_or_else(PoisonError::into_inner);
        if let Ok(found) = found {
            *shown = Some(found);
        }
        shown.unwrap_or(Orientation::PortraitUp)
    }

    fn stop_recording(&self) -> Result<Recording, LinkFailure> {
        wire::recording(&self.session(jni_str!("stopRecording"))?)
    }

    fn cancel_recording(&self) -> Result<(), LinkFailure> {
        self.session(jni_str!("cancelRecording")).map(drop)
    }

    fn close_device(&self) -> Result<(), LinkFailure> {
        let mut held = self.token.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(token) = *held else {
            return Ok(());
        };
        with_host(|env, class, _| {
            let returned = env
                .call_static_method(
                    class,
                    jni_str!("close"),
                    jni_sig!("(I)[B"),
                    &[JValue::Int(token as i32)],
                )?
                .l()?;
            reply(env, returned).map(drop)
        })?;
        *held = None;
        Ok(())
    }
}
