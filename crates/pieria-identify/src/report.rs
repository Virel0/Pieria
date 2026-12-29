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
    /// Whether a media file is all there; `None` for other files and those that can't be read.
    pub whole: Option<Whole>,
    /// Large blocks of data in a media file that no stream or header accounts for, in the file's
    /// order; `None` where they weren't looked for.
    pub unaccounted: Option<Vec<Block>>,
    /// Stretches of a megabyte or more of zeros outside padding in a media file, or one of no known
    /// kind, as a download leaves the pieces it lacks; `None` where they weren't looked for.
    pub empty: Option<Vec<Empty>>,
    /// The files attached to a media file and its cover pictures, in `pieria probe`'s order, the
    /// first thousand of them; `None` where they couldn't be read.
    pub attachments: Option<Vec<Attached>>,
    /// What the lines of a text subtitle file hold; `None` for other files.
    pub text: Option<Text>,
}

/// What the lines of a text subtitle file hold, or of another text named as one. Lines are
/// counted from 1, and each list stops at a thousand.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Text {
    /// How many of the file's bytes were read, from its start.
    pub read: u64,
    /// How many lines they hold.
    pub lines: u64,
    /// How many lines are neither timed text nor another part of the format, such as a header or
    /// a comment.
    pub untimed: u64,
    /// The first of those.
    pub first_untimed: Option<u64>,
    /// How many lines hold the fonts and pictures an ASS script carries as text. They aren't
    /// looked into.
    pub attached: u64,
    /// Lines that show more than a thousand characters.
    pub long: Vec<Stretch>,
    /// Data written as letters and digits (base64 or hexadecimal), 256 characters or more.
    pub encoded: Vec<Stretch>,
    /// Commands for a system's shell, from a short list of common ones.
    pub commands: Vec<Command>,
}

/// Some of a text's characters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Stretch {
    /// The line they start on.
    pub line: u64,
    /// How many there are.
    pub length: u64,
}

/// A command in a text.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Command {
    /// Its line.
    pub line: u64,
    /// Which of the listed ones it is.
    pub command: String,
}

/// A file attached to a media file, or a cover picture: what it is next to what it claims to be.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Attached {
    /// Its place among the streams, as `pieria probe` numbers it.
    pub index: usize,
    /// Its file name, or a music file's picture's description, often empty.
    pub name: String,
    /// The media type the file gives it, such as `font/ttf`.
    pub claimed_type: String,
    /// Its size in bytes.
    pub size: u64,
    /// What its bytes are.
    pub kind: Kind,
    /// What such files are for.
    pub group: Group,
    /// Whether that's what the media type says, if it's one known here. Any font fits any font's
    /// type, as writers mix them up.
    pub type_fits: Option<bool>,
    /// Whether files of this kind have its name's extension, if it's one known here.
    pub extension_fits: Option<bool>,
}

/// A block of data in a media file that no stream or header accounts for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Block {
    /// Where it is in the file's structure.
    pub place: Place,
    /// Where it starts, in bytes from the file's start.
    pub at: u64,
    /// How many bytes it takes.
    pub size: u64,
    /// What its bytes are.
    pub kind: Kind,
    /// What such files are for.
    pub group: Group,
}

/// Where a [`Block`] is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
pub enum Place {
    /// Before the media starts.
    Before,
    /// After it ends.
    After,
    /// Between two parts of it.
    Between,
    /// In a part that says it's padding, which should be zeros or nothing much.
    Padding,
    /// In a part of a type its format doesn't have.
    UnknownPart,
    /// In the packets of a stream the file doesn't list.
    UndeclaredStream,
    /// Among its media data, between the packets its index lists.
    MediaData,
}

/// A stretch of zeros.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Empty {
    /// Where it starts, in bytes from the file's start.
    pub at: u64,
    /// How many bytes it takes.
    pub size: u64,
}

/// Whether a media file is all there, by its own headers and what it holds.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Whole {
    /// Whether the file ends before its own structure does. `None` where nothing in it tells, as
    /// in a stream of frames that ends with a whole one.
    pub cut_short: Option<bool>,
    /// How large the file's headers say it is, where they do.
    pub expected_size: Option<u64>,
    /// How long the file's headers say it plays, in nanoseconds, where they do.
    pub duration_ns: Option<u64>,
    /// Whether what it holds lasts that long and no longer: to two seconds, or for a long file
    /// to a fiftieth of it but no more than a minute.
    pub duration_fits: Option<bool>,
    /// Its audio and video streams.
    pub streams: Vec<StreamEnd>,
}

/// Where a stream's packets end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct StreamEnd {
    /// The stream's place in `pieria probe`'s list.
    pub index: usize,
    /// When its last packet in the file ends, in nanoseconds from the start of the file's
    /// timeline, where that was found.
    pub end_ns: Option<u64>,
    /// Whether that's as long as the file plays, by its headers or else by its longest stream,
    /// to the same tolerance as [`Whole::duration_fits`].
    pub reaches_end: Option<bool>,
}
