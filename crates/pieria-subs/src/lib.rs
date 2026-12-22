//! Subtitles, as Melete serves them to players and to its ASS renderer: reading SubRip
//! (SRT), ASS and SSA, WebVTT (W3C) and 3GPP timed text (MP4's `tx3g`, 3GPP TS 26.245), from
//! files or from Matroska and MP4 tracks, and writing WebVTT and ASS.
//!
//! Every format is read into [`Subtitles`]: events whose text is in ASS's markup, the richest of
//! the four, so any of them can be written as either. That is also how ffmpeg converts them,
//! and where ffmpeg's output has a quirk a player could notice, the writers follow the
//! specification instead; `docs/observations/subtitles.md` lists each difference.
//!
//! - [`read_file`] reads a subtitle file, telling its format from its first line.
//! - [`from_matroska`] reads a Matroska track's blocks, [`from_tx3g`] an MP4 track's samples.
//! - [`to_webvtt`] and [`to_ass`] write them out.
//! - [`fonts`] picks the fonts among a video's attachments.
//!
//! Picture subtitles are decoded into [`Picture`]s, rectangles of palette-indexed pixels with
//! their times, which [`png`] writes as images: [`Pgs`] decodes Blu-ray's, [`Dvb`] DVB's and [`VobSub`] DVD's.

#![forbid(unsafe_code)]

mod ass;
mod ass_out;
mod colours;
mod dvb;
pub mod fonts;
mod lines;
mod matroska;
mod pgs;
pub mod picture;
mod png;
mod srt;
pub mod styles;
mod time;
mod tx3g;
mod vobsub;
mod vtt;
mod vtt_out;
mod ycbcr;

use pieria_core::{Error, Limits};

pub use ass_out::to_ass;
pub use dvb::Dvb;
pub use matroska::{Block, durations, from_matroska, reads_matroska};
pub use pgs::Pgs;
pub use picture::{Packet, Picture, Rect, Rgba};
pub use png::png;
pub use tx3g::{Sample, from_tx3g};
pub use vobsub::VobSub;
pub use vtt_out::{to_webvtt, to_webvtt_limited};

/// A subtitle track: its events, and the ASS script they belong to, if it came with one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Subtitles {
    /// The script's header and trailer: an ASS or SSA file's own, or one made from a `tx3g`
    /// track's sample description; None for SubRip and WebVTT, which are written with a plain
    /// default style.
    pub script: Option<Script>,
    /// The events, in the order they were read.
    pub events: Vec<Event>,
}

/// An ASS or SSA script around its events.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Script {
    /// Its lines up to the events: everything up to and including the `[Events]` section's
    /// `Format:` line.
    pub header: Vec<String>,
    /// The lines after that which aren't dialogue: comments, blank lines, sections after the
    /// events. ASS keeps them after the events.
    pub trailer: Vec<String>,
}

/// One event: a piece of text shown for a while.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    /// When it's shown, in nanoseconds.
    pub start_ns: i64,
    /// For how long, in nanoseconds.
    pub duration_ns: i64,
    /// Its place in the script, which ASS writes events in: the order of an ASS file's lines,
    /// a Matroska block's ReadOrder field, or the order of the start times otherwise.
    pub read_order: u64,
    /// Its layer: events on higher layers are drawn over lower ones.
    pub layer: i64,
    /// Its style's name.
    pub style: String,
    /// Who speaks it.
    pub name: String,
    /// Its left margin, as written (`0` or `0000` for the style's).
    pub margin_l: String,
    /// Its right margin, as written.
    pub margin_r: String,
    /// Its vertical margin, as written.
    pub margin_v: String,
    /// Its transition effect, as written.
    pub effect: String,
    /// Its text, in ASS's markup: `\N` for a line break, `{\i1}` and the like for styling.
    pub text: String,
}

impl Event {
    /// An event with the default style and no margins, name or effect.
    fn plain(start_ns: i64, duration_ns: i64, text: String) -> Self {
        Self {
            start_ns,
            duration_ns: duration_ns.max(0),
            read_order: 0,
            layer: 0,
            style: "Default".to_owned(),
            name: String::new(),
            margin_l: "0".to_owned(),
            margin_r: "0".to_owned(),
            margin_v: "0".to_owned(),
            effect: String::new(),
            text,
        }
    }
}

/// The text subtitle formats [`read_file`] reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    /// SubRip (`.srt`).
    SubRip,
    /// ASS or SSA (`.ass`, `.ssa`).
    Ass,
    /// WebVTT (`.vtt`).
    WebVtt,
}

/// The format of the subtitle file `data`, from its first line: `WEBVTT`, `[Script Info]`, or
/// a SubRip timing line in its first few lines; None for anything else.
pub fn format(data: &[u8]) -> Option<Format> {
    let text = lines::decode(data);
    let first: Vec<lines::Line<'_>> = lines::split(head(&text), &Limits::default()).ok()?;
    let mut lines = first.iter().map(|l| l.text.trim());
    let first = lines.clone().find(|l| !l.is_empty())?;
    if vtt::is_signature(first) {
        Some(Format::WebVtt)
    } else if first.eq_ignore_ascii_case("[Script Info]") {
        Some(Format::Ass)
    } else if lines.any(|l| srt::timing(l).is_some()) {
        Some(Format::SubRip)
    } else {
        None
    }
}

/// The first 4 KiB of `text`, where a format shows itself.
fn head(text: &[u8]) -> &[u8] {
    text.get(..4096).unwrap_or(text)
}

/// Reads the subtitle file `data`, in UTF-8 or in UTF-16 with a byte-order mark, telling its
/// format by [`format`], within `limits`. Events whose text isn't valid UTF-8 are left out.
pub fn read_file(data: &[u8], limits: &Limits) -> Result<Subtitles, Error> {
    let format = format(data).ok_or(Error::Unsupported {
        at: 0,
        what: "a file that isn't SubRip, ASS, SSA or WebVTT",
    })?;
    let text = lines::decode(data);
    let lines = lines::split(&text, limits)?;
    Ok(match format {
        Format::SubRip => srt::parse(&lines),
        Format::Ass => ass::parse(&lines),
        Format::WebVtt => vtt::parse(&lines),
    })
}

/// Gives events read in no order of their own their place by start time, as players show them.
fn in_start_order(mut events: Vec<Event>) -> Vec<Event> {
    events.sort_by_key(|e| e.start_ns);
    for (order, event) in (0..).zip(events.iter_mut()) {
        event.read_order = order;
    }
    events
}

#[cfg(test)]
mod tests;
