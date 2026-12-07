#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CameraPosition {
    Front,
    Back,
    External,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PermissionState {
    NotDetermined,
    Granted,
    Denied,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Orientation {
    PortraitUp,
    LandscapeLeft,
    LandscapeRight,
    PortraitDown,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CameraId(pub String);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CameraInfo {
    pub id: CameraId,
    pub name: String,
    pub position: CameraPosition,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resolution {
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PhotoOptions {
    pub resolution: Option<Resolution>,
    pub mime: Option<&'static str>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Photo {
    pub data: Vec<u8>,
    pub mime: &'static str,
    pub resolution: Resolution,
    pub orientation: Orientation,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RecordingOptions {
    pub resolution: Option<Resolution>,
    pub fps: Option<u32>,
    pub mime: Option<&'static str>,
    pub audio: bool,
    pub orientation: Option<Orientation>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recording {
    pub data: Vec<u8>,
    pub mime: &'static str,
    pub resolution: Resolution,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub data: Vec<u8>,
    pub resolution: Resolution,
    pub orientation: Orientation,
}
