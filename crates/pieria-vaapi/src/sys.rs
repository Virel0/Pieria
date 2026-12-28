//! The only code that calls libva, behind [`Display`]'s safe methods. libva is loaded at run
//! time by its standard names, so a machine without it gets a report saying so rather than
//! failing to start. Each `unsafe` block says what makes its call sound. Every value libva or a
//! driver hands back is checked before it's used: counts against the space Pieria gave, strings
//! for length, statuses for success.
//!
//! A [`Display`] owns its render node's file and libva's display on it, and terminates the
//! display before the file closes and the libraries unload. libva's own messages to standard
//! error are turned off on every display, as Pieria doesn't log. A display may be shared between
//! threads: a decoder's surfaces are lent to an encoder working beside it on the same one
//! (`surface`).

use std::ffi::{c_char, c_int};
use std::fs::File;
use std::os::fd::AsRawFd;
use std::path::Path;
use std::ptr;
use std::sync::Arc;

use pieria_core::{Error as CoreError, Limit};

pub(crate) use load::{Libva, LoadError};

use crate::driver::{Driver, Failure, InitAnswer, NodeAnswer};
use crate::ffi::{self, ConfigAttrib};
use crate::nodes::Node;
use crate::query::{MAX_ENTRYPOINTS, MAX_PROFILES, MAX_VENDOR};

mod context;
mod decode;
mod encode;
mod load;
mod process;
mod reader;
mod surface;
mod writer;

pub(crate) use decode::{Session, Setup};
pub(crate) use encode::{EncodeSession, EncodeSetup};
pub(crate) use process::{Colour, ProcessSession, ProcessSetup};
pub(crate) use reader::Reader;
pub(crate) use surface::Surface;
pub(crate) use writer::{Writer, Written};

/// The most profiles or entrypoints a driver may say it lists before Pieria refuses to make room
/// for them: several times what libva names.
const MOST_LISTED: c_int = 4 * MAX_PROFILES as c_int;

/// libva's display on one render node, initialised.
pub(crate) struct Display {
    f: load::Functions,
    handle: ffi::Display,
    version: (i32, i32),
    /// The render node's name: `renderD128`.
    node_name: String,
    // Closed and unloaded after `drop` has terminated the display.
    _node: File,
    _libraries: Arc<load::Libraries>,
}

// SAFETY: nothing of a display belongs to the thread that opened it: libva documents every
// function as callable from any thread (va.h, "Multithreading Guide"), the node's file and the
// libraries are the process's, and the fields are only read once the display is open.
unsafe impl Send for Display {}
// SAFETY: as above, and libva and its drivers lock their own state against calls made at once
// (the same guide, whose example decodes on one thread and encodes the same surfaces on another,
// through one display). What the guide leaves to the caller is each object's own order of use. Only
// a session's own methods, which take it whole, make its buffers and submit jobs on its context.
// But any thread that waits for a surface may destroy the buffers of the jobs on it, and the
// context after them, another session's too: every libva function may be called from any thread,
// and these have one holder left and no job that uses them, so no other call can name them
// (`context`, `surface`). A surface two sessions share is written by neither while the other holds it
// (`crate::slots`).
unsafe impl Sync for Display {}

fn va_ok(status: ffi::Status) -> Result<(), Failure> {
    match status {
        ffi::STATUS_SUCCESS => Ok(()),
        status => Err(Failure::Va(status)),
    }
}

fn too_many() -> Failure {
    Failure::Limit(CoreError::TooLarge {
        at: 0,
        limit: Limit::Elements,
    })
}

impl Display {
    /// Opens the render node at `path` and initialises libva's display on it, with libva's
    /// messages turned off.
    pub(crate) fn open(va: &Libva, path: &Path) -> Result<Self, Failure> {
        let node = File::options()
            .read(true)
            .write(true)
            .open(path)
            .map_err(|e| Failure::Open(e.kind()))?;
        // SAFETY: the descriptor is an open render node, kept open by `node` for as long as the
        // display lives (closed only after `drop` terminates it).
        let handle = unsafe { (va.f.get_display_drm)(node.as_raw_fd()) };
        if handle.is_null() {
            return Err(Failure::NoDisplay);
        }
        let mut display = Self {
            f: va.f,
            handle,
            version: (0, 0),
            node_name: path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
            _node: node,
            _libraries: Arc::clone(&va.libraries),
        };
        // SAFETY: a display libva just made; a null callback turns its messages off, and the
        // previous callback returned is libva's own default, not needed again.
        unsafe {
            (display.f.set_error_callback)(handle, None, ptr::null_mut());
            (display.f.set_info_callback)(handle, None, ptr::null_mut());
        }
        let (mut major, mut minor) = (0, 0);
        // SAFETY: the display is libva's, not yet initialised; the call writes two ints through
        // pointers to live locals.
        va_ok(unsafe { (display.f.initialize)(handle, &mut major, &mut minor) })?;
        display.version = (major, minor);
        Ok(display)
    }

    /// The driver's description of itself, at most [`MAX_VENDOR`] bytes of it.
    pub(crate) fn vendor(&self) -> Option<String> {
        // SAFETY: an initialised display; libva returns a pointer to a string it owns, NUL
        // terminated, or null.
        let text: *const c_char = unsafe { (self.f.query_vendor_string)(self.handle) };
        if text.is_null() {
            return None;
        }
        let mut bytes = Vec::new();
        for i in 0..MAX_VENDOR {
            // SAFETY: the string is NUL terminated, and reading stops at its NUL, so every byte
            // read is inside it.
            let byte = unsafe { text.add(i).cast::<u8>().read() };
            if byte == 0 {
                break;
            }
            bytes.push(byte);
        }
        Some(String::from_utf8_lossy(&bytes).into_owned())
    }

    /// The render node's name.
    pub(crate) fn node_name(&self) -> &str {
        &self.node_name
    }

    /// The node and the driver's description of itself.
    pub(crate) fn description(&self) -> String {
        match self.vendor() {
            Some(vendor) => format!("{}: {vendor}", self.node_name),
            None => self.node_name.clone(),
        }
    }

    /// A list the driver fills: room for as many entries as `most` says it may write, then
    /// `query` called with that room and the count it writes back, checked to fit.
    fn list(
        &self,
        most: ffi::MaxNum,
        query: impl FnOnce(*mut i32, *mut c_int) -> ffi::Status,
    ) -> Result<Vec<i32>, Failure> {
        // SAFETY: an initialised display; the call only answers a number.
        let capacity = unsafe { most(self.handle) };
        if capacity <= 0 {
            return Ok(Vec::new());
        }
        if capacity > MOST_LISTED {
            return Err(too_many());
        }
        let mut list = vec![0; usize::try_from(capacity).unwrap_or(0)];
        let mut count: c_int = 0;
        va_ok(query(list.as_mut_ptr(), &mut count))?;
        let count = usize::try_from(count).map_err(|_| Failure::Va(-1))?;
        if count > list.len() {
            return Err(too_many());
        }
        list.truncate(count);
        Ok(list)
    }

    /// The profiles the driver lists.
    pub(crate) fn profiles(&self) -> Result<Vec<i32>, Failure> {
        let (handle, query) = (self.handle, self.f.query_config_profiles);
        self.list(self.f.max_num_profiles, |list, count| {
            // SAFETY: `list` has room for the `vaMaxNumProfiles` entries libva says it may
            // write, and `count` is a live int.
            unsafe { query(handle, list, count) }
        })
    }

    /// What the driver does with `profile`.
    pub(crate) fn entrypoints(&self, profile: i32) -> Result<Vec<i32>, Failure> {
        let (handle, query) = (self.handle, self.f.query_config_entrypoints);
        let list = self.list(self.f.max_num_entrypoints, |list, count| {
            // SAFETY: `list` has room for the `vaMaxNumEntrypoints` entries libva says it may
            // write, and `count` is a live int.
            unsafe { query(handle, profile, list, count) }
        })?;
        Ok(list.into_iter().take(MAX_ENTRYPOINTS + 1).collect())
    }

    /// The values of the attributes `types` for `profile` and `entrypoint`.
    pub(crate) fn attributes(
        &self,
        profile: i32,
        entrypoint: i32,
        types: &[i32],
    ) -> Result<Vec<u32>, Failure> {
        let mut attribs: Vec<ConfigAttrib> = types
            .iter()
            .map(|&type_| ConfigAttrib { type_, value: 0 })
            .collect();
        let count = c_int::try_from(attribs.len()).map_err(|_| too_many())?;
        // SAFETY: an initialised display; `attribs` holds `count` attributes, which the driver
        // fills in place.
        va_ok(unsafe {
            (self.f.get_config_attributes)(
                self.handle,
                profile,
                entrypoint,
                attribs.as_mut_ptr(),
                count,
            )
        })?;
        Ok(attribs.iter().map(|a| a.value).collect())
    }
}

impl Drop for Display {
    fn drop(&mut self) {
        // SAFETY: the display libva made for this node, terminated once, before its node's file
        // closes and the libraries unload (fields drop after this). Terminating also frees a
        // display whose initialisation failed. A failure leaves nothing more to free.
        let _ = unsafe { (self.f.terminate)(self.handle) };
    }
}

/// Every render node, each with its display or why it has none: the [`Driver`] that answers
/// with libva.
pub(crate) struct System {
    nodes: Vec<Node>,
    displays: Vec<Result<Display, Failure>>,
}

impl System {
    /// Opens a display on each of `nodes`.
    pub(crate) fn open(va: &Libva, nodes: Vec<Node>) -> Self {
        let displays = nodes.iter().map(|n| Display::open(va, &n.path)).collect();
        Self { nodes, displays }
    }

    fn display(&self, device: usize) -> Result<&Display, Failure> {
        match self.displays.get(device) {
            Some(Ok(display)) => Ok(display),
            Some(Err(e)) => Err(e.clone()),
            None => Err(Failure::NoDisplay),
        }
    }
}

impl Driver for System {
    fn device_count(&self) -> usize {
        self.nodes.len()
    }

    fn node(&self, device: usize) -> NodeAnswer {
        self.nodes
            .get(device)
            .map(|n| n.answer.clone())
            .unwrap_or_default()
    }

    fn initialized(&self, device: usize) -> Result<InitAnswer, Failure> {
        let display = self.display(device)?;
        Ok(InitAnswer {
            version: display.version,
            vendor: display.vendor(),
        })
    }

    fn profiles(&self, device: usize) -> Result<Vec<i32>, Failure> {
        self.display(device)?.profiles()
    }

    fn entrypoints(&self, device: usize, profile: i32) -> Result<Vec<i32>, Failure> {
        self.display(device)?.entrypoints(profile)
    }

    fn attributes(
        &self,
        device: usize,
        profile: i32,
        entrypoint: i32,
        types: &[i32],
    ) -> Result<Vec<u32>, Failure> {
        self.display(device)?.attributes(profile, entrypoint, types)
    }
}

#[cfg(test)]
pub(crate) mod fake;
#[cfg(test)]
mod tests;
