//! Loading libva and libva-drm and looking up the functions Pieria calls.

use std::rc::Rc;

use libloading::Library;

use crate::ffi;

const LIBVA: &str = "libva.so.2";
const LIBVA_DRM: &str = "libva-drm.so.2";

/// The two libraries, kept loaded while anything made through them lives. libva-drm is
/// unloaded first, as it is built on libva.
pub(crate) struct Libraries {
    _drm: Library,
    _va: Library,
}

/// The libva functions Pieria calls.
#[derive(Clone, Copy)]
pub(crate) struct Functions {
    pub(crate) get_display_drm: ffi::GetDisplayDrm,
    pub(crate) set_error_callback: ffi::SetCallback,
    pub(crate) set_info_callback: ffi::SetCallback,
    pub(crate) initialize: ffi::Initialize,
    pub(crate) terminate: ffi::Terminate,
    pub(crate) query_vendor_string: ffi::QueryVendorString,
    pub(crate) max_num_profiles: ffi::MaxNum,
    pub(crate) max_num_entrypoints: ffi::MaxNum,
    pub(crate) query_config_profiles: ffi::QueryConfigProfiles,
    pub(crate) query_config_entrypoints: ffi::QueryConfigEntrypoints,
    pub(crate) get_config_attributes: ffi::GetConfigAttributes,
}

/// libva, loaded.
pub(crate) struct Libva {
    pub(crate) f: Functions,
    pub(crate) libraries: Rc<Libraries>,
}

/// Why libva couldn't be loaded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LoadError {
    /// A library isn't installed.
    NoLibrary,
    /// A library lacks a function Pieria calls: older than VA-API 1.0.
    Missing,
}

fn load(name: &str) -> Result<Library, LoadError> {
    // SAFETY: loading runs the library's initialisers, as in any program using VA-API; only
    // libva's standard file names are loaded, from the system's search path.
    unsafe { Library::new(name) }.map_err(|_| LoadError::NoLibrary)
}

/// Looks up `name` in `library` as a `T`.
fn symbol<T: Copy>(library: &Library, name: &[u8]) -> Result<T, LoadError> {
    // SAFETY: each `T` asked for is the signature libva's headers give for `name` (in `ffi`),
    // and the pointer is only called while `Libraries` keeps `library` loaded.
    unsafe { library.get::<T>(name) }
        .map(|f| *f)
        .map_err(|_| LoadError::Missing)
}

impl Libva {
    /// Loads libva and libva-drm by their standard names.
    pub(crate) fn load() -> Result<Self, LoadError> {
        let va = load(LIBVA)?;
        let drm = load(LIBVA_DRM)?;
        let f = Functions {
            get_display_drm: symbol(&drm, b"vaGetDisplayDRM\0")?,
            set_error_callback: symbol(&va, b"vaSetErrorCallback\0")?,
            set_info_callback: symbol(&va, b"vaSetInfoCallback\0")?,
            initialize: symbol(&va, b"vaInitialize\0")?,
            terminate: symbol(&va, b"vaTerminate\0")?,
            query_vendor_string: symbol(&va, b"vaQueryVendorString\0")?,
            max_num_profiles: symbol(&va, b"vaMaxNumProfiles\0")?,
            max_num_entrypoints: symbol(&va, b"vaMaxNumEntrypoints\0")?,
            query_config_profiles: symbol(&va, b"vaQueryConfigProfiles\0")?,
            query_config_entrypoints: symbol(&va, b"vaQueryConfigEntrypoints\0")?,
            get_config_attributes: symbol(&va, b"vaGetConfigAttributes\0")?,
        };
        Ok(Self {
            f,
            libraries: Rc::new(Libraries { _drm: drm, _va: va }),
        })
    }
}
