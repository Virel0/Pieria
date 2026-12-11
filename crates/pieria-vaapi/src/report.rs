//! What [`capabilities`](crate::capabilities) found: Pieria's own types.

/// The render nodes on this machine that Pieria could use through VA-API, and what each one's
/// driver offers.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Capabilities {
    /// Whether VA-API could be used at all.
    pub status: Status,
    /// That render nodes past the first [`MAX_NODES`](crate::MAX_NODES) were left out, or why
    /// libva couldn't be used; never anything from the machine.
    pub detail: Option<String>,
    /// Every render node, in the order of their numbers.
    pub devices: Vec<Device>,
}

/// Whether VA-API could be used at all.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "kebab-case"))]
pub enum Status {
    /// At least one render node's driver started.
    Available,
    /// libva (`libva.so.2` and `libva-drm.so.2`) couldn't be loaded.
    NoLibrary,
    /// There is no render node (`/dev/dri/renderD*`).
    NoDevices,
    /// Render nodes are there, but no driver started on any of them.
    NoDriver,
}

/// One render node, as its VA-API driver describes it.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Device {
    /// The node's name, such as `renderD128`.
    pub node: String,
    /// Where the GPU sits on the PCI bus, as `domain:bus:device.function` in hexadecimal, as the
    /// system names it; None for a GPU that isn't on PCI.
    pub pci_bus: Option<String>,
    /// Whether its driver started.
    pub status: DeviceStatus,
    /// Why it isn't available: a `VAStatus` name, an error kind, or that a list went past
    /// Pieria's limits.
    pub detail: Option<String>,
    /// The VA-API version libva offers with this driver, such as `1.20`.
    pub api_version: Option<String>,
    /// The driver's description of itself.
    pub vendor: Option<String>,
    /// Each profile the driver lists, in its order.
    pub profiles: Vec<Profile>,
    /// Questions about this device that failed, as `VAStatus` names, and lists cut short; the
    /// rest of the report stands.
    pub problems: Vec<String>,
}

/// Whether a render node's driver started.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "kebab-case"))]
pub enum DeviceStatus {
    /// It started and answered.
    Available,
    /// The node couldn't be opened, such as for want of permission.
    Unopened,
    /// No VA-API driver started on it: none is installed for its GPU, or it failed.
    NoDriver,
}

/// A profile and what the driver does with it.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Profile {
    /// The codec and profile, such as `h264-high` or `hevc-main-10`, or `profile-N` for a
    /// value this build has no name for.
    pub profile: String,
    /// What the driver does with it: `decode`, `encode`, `encode-low-power`,
    /// `video-processing`, or `entrypoint-N`.
    pub entrypoints: Vec<String>,
    /// For decoding, what the driver says it takes.
    pub decode: Option<Decode>,
}

/// What a driver decodes for one profile.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Decode {
    /// The picture formats it decodes into, such as `4:2:0` and `4:2:0 10-bit`.
    pub formats: Vec<String>,
    /// The widest picture, where the driver says.
    pub max_width: Option<u32>,
    /// The tallest picture, where the driver says.
    pub max_height: Option<u32>,
}
