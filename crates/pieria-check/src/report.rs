//! What a check reports.

use crate::scan::Finding;

/// The report's version. It changes when a field's meaning does, or one goes; new fields may come
/// without.
pub const SCHEMA: u32 = 1;

/// What a check found out about a file. It holds evidence, not a verdict. A finding that is
/// `None` wasn't told, and `not_told` has an entry that says why.
#[derive(Debug, Clone)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct Report {
    /// The version, [`SCHEMA`].
    pub schema: u32,
    /// The file as `pieria probe` describes it, or `None` if its header didn't fit the limits.
    /// Streams are named by their `index` in it everywhere below.
    pub file: Option<pieria_probe::Report>,
    /// Which of the file's attachments are fonts, by their place in its `attachments`.
    pub fonts: Vec<usize>,
    /// Each audio track.
    pub audio: Vec<AudioTrack>,
    /// Each pair of audio tracks.
    pub alike: Vec<Pair>,
    /// Each subtitle track.
    pub subtitles: Vec<SubtitleTrack>,
    /// Every finding above that is `None`, and why.
    pub not_told: Vec<NotTold>,
    /// The limits the check was given.
    pub max_bytes: u64,
    /// The same, for its time in milliseconds.
    pub max_ms: u64,
    /// Bytes asked for and received, those never looked at included.
    pub bytes_read: u64,
    /// How many reads they took.
    pub reads: u64,
    /// How long the check took.
    pub elapsed_ms: u64,
}

/// What was heard of an audio track.
#[derive(Debug, Clone)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct AudioTrack {
    /// Its stream.
    pub stream: usize,
    /// The passages heard, in order of time.
    pub passages: Vec<Passage>,
    /// Whether every passage is silent.
    pub silent: Option<bool>,
    /// Whether any of its sound didn't decode, or wasn't where the file's times put it.
    pub damaged: Option<bool>,
    /// Whether its sound stops short at a frequency, as a lossy source's does.
    pub cut_off: Option<bool>,
    /// The frequency, where it does.
    pub cut_off_hz: Option<u32>,
}

/// A few seconds of a track.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct Passage {
    /// Where its sound starts, from the film's start; nearly, in a transport stream.
    pub at_ms: u64,
    /// How long its sound goes on for.
    pub length_ms: u64,
    /// How much of that was heard: less where there are holes in it.
    pub heard_ms: u64,
    /// Its largest sample in dB below full scale, or `None` if every one is 0.
    pub peak_db: Option<f32>,
    /// The mean level of its loudest channel, likewise.
    pub level_db: Option<f32>,
    /// The share of it that is much quieter than what's around it, as the pauses of speech are.
    pub pauses: f32,
    /// What its waveform shows that may be damage, as `pieria audio-check` finds it: leads for
    /// listening, which `damaged` doesn't count.
    pub leads: Vec<Finding>,
}

/// How two audio tracks compare.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct Pair {
    /// Their streams.
    pub streams: [usize; 2],
    /// Whether they hold the same sound.
    pub same: Option<bool>,
    /// The passages compared, and those of them in which somebody seems to speak.
    pub passages: usize,
    /// See `passages`.
    pub spoken: usize,
    /// How many bits of two fifths of a second were compared.
    pub bits: usize,
    /// The share of them that are alike, and that aren't; the rest lies between.
    pub alike: f32,
    /// See `alike`.
    pub unlike: f32,
    /// The likeness of the middle one, from 0 to 1.
    pub likeness: Option<f32>,
    /// How much later the first track's sound comes than the second's.
    pub later_ms: Option<f32>,
}

/// What a subtitle track holds.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct SubtitleTrack {
    /// Its stream.
    pub stream: usize,
    /// How its lines were counted.
    pub counted: Counted,
    /// The lines counted. Of pictures, about: many are an entry to show and one to clear.
    pub lines: u64,
    /// Where the first starts, from the film's start.
    pub first_ms: Option<u64>,
    /// Where the last starts.
    pub last_ms: Option<u64>,
    /// The film's length in minutes, begun ones included.
    pub minutes: u64,
    /// How many of them have a line starting in them.
    pub minutes_with_lines: u64,
    /// Lines that start at the same moment as another.
    pub together: u64,
    /// How many lines were read, and how many of those are put somewhere on the picture, drawn or
    /// timed by the syllable, as signs and songs are, rather than shown plainly at its foot.
    pub read: u64,
    /// See `read`.
    pub placed: u64,
    /// How many of them have no text.
    pub blank: u64,
    /// The minutes lines were read from, and how many of those have a plain one.
    pub minutes_read: u64,
    /// See `minutes_read`.
    pub minutes_plain: u64,
    /// Whether it has lines beyond the film's first five minutes.
    pub after_start: Option<bool>,
    /// Whether its lines run through the film as dialogue does; `false` for a track of signs,
    /// songs or a few forced lines.
    pub dialogue: Option<bool>,
}

/// How a track's lines were counted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
pub enum Counted {
    /// From the file's index, which has them all.
    Index,
    /// By reading the file through, a small one, as far as it can be read.
    Whole,
    /// Only those at the places the sound was heard at.
    Passages,
}

/// Findings that weren't told, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct NotTold {
    /// Which finding.
    pub finding: Finds,
    /// Of which streams: one, or the two of a pair; none for the file.
    pub streams: Vec<usize>,
    /// Why not.
    pub reason: Reason,
}

/// What a check finds out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
pub enum Finds {
    /// [`Report::file`], and so everything else.
    File,
    /// [`AudioTrack::silent`].
    Silent,
    /// [`AudioTrack::damaged`].
    Damaged,
    /// [`AudioTrack::cut_off`].
    CutOff,
    /// [`Pair::same`].
    Same,
    /// [`SubtitleTrack::after_start`].
    AfterStart,
    /// [`SubtitleTrack::dialogue`].
    Dialogue,
}

/// Why something wasn't told.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
pub enum Reason {
    /// The limit on bytes was reached first.
    Bytes,
    /// The limit on time was.
    Time,
    /// Pieria doesn't decode the codec, or this form of it.
    Codec,
    /// What's there doesn't decode, or its index doesn't read.
    Damaged,
    /// The file has no index to find the places or the lines by, and is too large to read whole.
    NoIndex,
    /// Nothing is where the index or the file's length puts it, as in a file that ends too soon.
    Missing,
    /// The track had no sound at a place.
    Empty,
    /// The film or what was heard is too short.
    Short,
    /// The file has more tracks, or lines, than are looked at.
    TooMany,
    /// Damage would go unnoticed: the codec has nothing to tell it by, or its file's reader
    /// doesn't say.
    Unchecked,
    /// The track is lossy itself, at a rate at which encoders cut off the top.
    Lossy,
    /// The track is lossy, at a rate the file doesn't say.
    RateUnknown,
    /// The sample rate is too low to hold the frequencies in question.
    SampleRate,
    /// Too little of the sound reaches the frequencies in question.
    Dull,
    /// A track of the two is silent.
    Silent,
    /// Too few passages have somebody speaking in them, which is where dubs differ.
    NoSpeech,
    /// The evidence is between what shows it and what rules it out.
    Unclear,
}
