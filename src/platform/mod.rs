pub mod android;
pub mod apple;
pub mod linux;
pub mod unsupported;
pub mod windows;

pub use android::AndroidBackend;
pub use apple::AppleBackend;
pub use linux::LinuxBackend;
pub use unsupported::UnsupportedBackend;
pub use windows::WindowsBackend;

use std::sync::Arc;

use crate::backend::Backend;

pub(crate) fn default_backend() -> Arc<dyn Backend> {
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    {
        apple::default_backend()
    }
    #[cfg(target_os = "android")]
    {
        android::default_backend()
    }
    #[cfg(target_os = "windows")]
    {
        windows::default_backend()
    }
    #[cfg(target_os = "linux")]
    {
        linux::default_backend()
    }
    #[cfg(not(any(
        target_os = "macos",
        target_os = "ios",
        target_os = "android",
        target_os = "windows",
        target_os = "linux"
    )))]
    {
        Arc::new(UnsupportedBackend)
    }
}
