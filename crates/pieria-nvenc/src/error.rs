use std::fmt;

use pieria_gpu::decode::DecodeError;

use crate::ffi;

/// Why NVENC couldn't encode. Messages name calls, statuses and settings, never picture data.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Error {
    /// The settings can't be encoded by anything: this rule is broken.
    Settings(&'static str),
    /// No NVIDIA driver to use: this library or function is missing.
    NoDriver(&'static str),
    /// The driver lists no CUDA device.
    NoDevice,
    /// The GPU's NVENC doesn't encode the codec asked for: this.
    NoCodec(&'static str),
    /// The driver offers NVENC only up to this API version, older than Pieria's.
    DriverTooOld {
        /// The driver's newest API version, major and minor.
        offers: (u32, u32),
    },
    /// This CUDA call returned this `CUresult`.
    Cuda {
        /// The call.
        call: &'static str,
        /// What it returned.
        code: u32,
    },
    /// This NVENC call returned this `NVENCSTATUS`.
    Nvenc {
        /// The call.
        call: &'static str,
        /// What it returned.
        status: u32,
    },
    /// The driver answered something Pieria doesn't accept: this.
    Driver(&'static str),
    /// Pictures kept on the GPU aren't of the size they were said to have
    /// ([`Lending::of`](crate::nvdec::Lending::of)).
    OtherSize {
        /// The size said.
        said: [u32; 2],
        /// The pictures' own.
        found: [u32; 2],
    },
    /// A size went past the [`Limits`](pieria_core::Limits).
    Limit(pieria_core::Error),
    /// The stream breaks a rule its headers must keep, and can't be gone on with (MPEG-2's).
    Stream(pieria_core::Error),
    /// Decoding stopped: the stream isn't one NVDEC decodes here, the driver reported a frame it
    /// failed to decode, or as `pieria-gpu`'s decoders stop.
    Decode(DecodeError),
}

impl Error {
    /// Whether the machine has no NVENC Pieria can use, rather than NVENC failing.
    pub fn unavailable(&self) -> bool {
        matches!(
            self,
            Self::NoDriver(_) | Self::NoDevice | Self::NoCodec(_) | Self::DriverTooOld { .. }
        )
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Settings(rule) => write!(f, "settings NVENC can't take: {rule}"),
            Self::NoDriver(what) => write!(f, "no NVIDIA driver: {what}"),
            Self::NoDevice => f.write_str("the NVIDIA driver lists no CUDA device"),
            Self::NoCodec(what) => f.write_str(what),
            Self::DriverTooOld {
                offers: (major, minor),
            } => write!(
                f,
                "the NVIDIA driver offers NVENC API {major}.{minor}, older than {}.{}",
                ffi::API_MAJOR,
                ffi::API_MINOR
            ),
            Self::Cuda { call, code } => write!(f, "{call} returned CUDA error {code}"),
            Self::Nvenc { call, status } => {
                let name = ffi::STATUS_NAMES
                    .get(*status as usize)
                    .copied()
                    .unwrap_or("an unknown status");
                write!(f, "{call} returned {name} ({status})")
            }
            Self::Driver(what) => write!(f, "the NVIDIA driver answered wrongly: {what}"),
            Self::OtherSize {
                said: [w, h],
                found: [width, height],
            } => write!(f, "pictures of {width}x{height}, not {w}x{h} as said"),
            Self::Limit(e) => write!(f, "past Pieria's limits: {e}"),
            Self::Stream(e) => e.fmt(f),
            Self::Decode(e) => e.fmt(f),
        }
    }
}

impl std::error::Error for Error {}

impl From<DecodeError> for Error {
    fn from(e: DecodeError) -> Self {
        Self::Decode(e)
    }
}

impl From<pieria_core::Error> for Error {
    fn from(e: pieria_core::Error) -> Self {
        Self::Limit(e)
    }
}
