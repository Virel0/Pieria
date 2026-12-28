//! What is said of a file: Pieria's own types, versioned by [`SCHEMA`].

use crate::kind::{Group, Kind};

/// The version of these types. It goes up when a field changes meaning or goes away; new fields
/// don't change it.
pub const SCHEMA: u32 = 1;

/// How much of a file is read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
pub enum Depth {
    /// What describes the file, at its start and its end.
    StartAndEnd,
    /// All of it.
    Everything,
}

/// What a file is, as far as was looked. Each field says what was seen and none that a file is
/// safe: `None`, `null` in JSON, is what wasn't or couldn't be checked.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Report {
    /// [`SCHEMA`], the version of these types.
    pub schema: u32,
    /// How much of the file was read.
    pub read: Depth,
    /// The file's size in bytes.
    pub size: u64,
    /// What its bytes are.
    pub kind: Kind,
    /// What such files are for.
    pub group: Group,
    /// The name's extension, in lower case, if the host gave a name with one.
    pub extension: Option<String>,
    /// What files with that extension are for, if it's one known here.
    pub extension_group: Option<Group>,
    /// Whether files of this kind have that extension, if it's one known here.
    pub extension_fits: Option<bool>,
    /// What Pieria's reader of this container found wrong in it, where it couldn't read it.
    pub problem: Option<String>,
    /// What in the file Pieria's reader of this container doesn't handle, where it couldn't
    /// read it: this says nothing against the file.
    pub unsupported: Option<String>,
}
