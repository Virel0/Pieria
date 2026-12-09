//! What [`capabilities`](crate::capabilities) found: Pieria's own types, versioned by
//! [`SCHEMA`].

/// The version of these types; raised when a field changes meaning or goes away.
pub const SCHEMA: u32 = 1;

/// The GPUs on this machine that Pieria could use through Vulkan, and their video operations.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Capabilities {
    /// [`SCHEMA`], the version of these types.
    pub schema: u32,
    /// Whether Vulkan could be used at all.
    pub vulkan: Status,
    /// What went wrong, when [`Capabilities::vulkan`] isn't [`Status::Available`] (a Vulkan
    /// result code's name or a limit), or that devices past the first 64 were left out; never
    /// anything from the machine.
    pub detail: Option<String>,
    /// The Vulkan version the loader offers, such as `1.4.321`.
    pub loader_version: Option<String>,
    /// Every device the loader lists, in its order.
    pub devices: Vec<Device>,
}

/// Whether Vulkan could be used at all.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "kebab-case"))]
pub enum Status {
    /// The loader answered and listed at least one device.
    Available,
    /// No Vulkan library could be loaded.
    NoLibrary,
    /// The loader offers only Vulkan 1.0, which can't describe video.
    LoaderTooOld,
    /// The loader is there but no driver would start (no Vulkan driver installed, or none for
    /// this GPU).
    NoDriver,
    /// The drivers started but listed no device.
    NoDevices,
    /// A driver's answer went past Pieria's limits, or a call failed.
    Failed,
}

/// One device, as its driver describes it.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Device {
    /// The driver's name for the device.
    pub name: String,
    /// The vendor, from its PCI vendor ID: `nvidia`, `amd`, `intel`, or another short name.
    pub vendor: String,
    /// The PCI vendor ID.
    pub vendor_id: u32,
    /// The vendor's ID for the device.
    pub device_id: u32,
    /// `discrete`, `integrated`, `virtual`, `cpu` or `other`.
    pub kind: String,
    /// The Vulkan version the device supports.
    pub api_version: String,
    /// The driver, where the device can say (Vulkan 1.2 or `VK_KHR_driver_properties`).
    pub driver: Option<DriverInfo>,
    /// Where the device sits on the PCI bus, as `domain:bus:device.function` in hexadecimal,
    /// where the driver offers `VK_EXT_pci_bus_info`.
    pub pci_bus: Option<String>,
    /// Each video codec operation the driver offers, in a fixed order.
    pub video: Vec<Operation>,
    /// Video codec operations the driver offers that this build has no name for, as their
    /// Vulkan flag bits in hexadecimal.
    pub unknown_operations: Vec<String>,
    /// Calls about this device that failed, as Vulkan result names, and lists cut short; the
    /// rest of the report stands.
    pub problems: Vec<String>,
}

/// The driver behind a device.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct DriverInfo {
    /// Which driver, from Vulkan's list: `nvidia-proprietary`, `mesa-radv`, `intel-mesa`, ...
    pub id: String,
    /// The driver's name for itself.
    pub name: String,
    /// The driver's description of its version and build.
    pub info: String,
    /// The driver version, decoded the way its vendor packs it.
    pub version: String,
}

/// A video codec operation and the profiles a device runs it for.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Operation {
    /// `decode-h264`, `decode-h265`, `decode-av1`, `decode-vp9`, `encode-h264`, `encode-h265`
    /// or `encode-av1`.
    pub operation: String,
    /// Whether the driver also lists the operation's Vulkan extension; without it Pieria asks
    /// nothing more about the operation.
    pub extension: bool,
    /// Each profile, chroma format and bit depth the driver accepts.
    pub profiles: Vec<Profile>,
}

/// What a device can do for one profile, chroma format and bit depth.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Profile {
    /// The codec's name for the profile, such as `high` or `main-10`.
    pub profile: String,
    /// `4:2:0`, `4:2:2`, `4:4:4` or `monochrome`.
    pub chroma: String,
    /// Bits per sample, the same for luma and chroma.
    pub bit_depth: u8,
    /// The smallest picture, as width and height.
    pub min_coded_extent: [u32; 2],
    /// The largest picture, as width and height.
    pub max_coded_extent: [u32; 2],
    /// How many reference pictures a session may keep.
    pub max_dpb_slots: u32,
    /// How many of them one picture may refer to.
    pub max_active_references: u32,
    /// For decoding, whether the decoded picture and the reference picture may be the same
    /// image (`coincide`), separate images (`distinct`), or either.
    pub dpb_and_output: Vec<String>,
    /// Formats of the pictures decoded into, or for encoding the pictures read from, by their
    /// Vulkan names; at most 32, then `(more formats than listed)` if the driver had more.
    pub picture_formats: Vec<String>,
    /// Formats of the reference pictures.
    pub dpb_formats: Vec<String>,
    /// For encoding, its rate control and quality.
    pub encode: Option<Encode>,
}

/// An encoder's rate control and quality for one profile.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Encode {
    /// `disabled` (constant quantizer), `cbr` and `vbr`, those the driver offers beside its
    /// default.
    pub rate_control_modes: Vec<String>,
    /// How many quality levels the driver has (speed against quality).
    pub max_quality_levels: u32,
    /// The highest bitrate it accepts, in bits per second.
    pub max_bitrate: u64,
}
