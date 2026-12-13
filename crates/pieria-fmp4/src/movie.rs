//! A whole MP4 audio file, not fragmented, as ffmpeg's `ipod` muxer writes music for Apple's
//! players (`docs/observations/m4a-writing.md`): a file type box, a movie box with one audio
//! track whose sample tables find every sample, then the samples in one media data box. The
//! headers and sample tables follow Apple's QuickTime File Format; the file type's brands and
//! the tags' layout, which Apple's format describes only for its own metadata, are written as
//! observed in ffmpeg's output.
//!
//! The movie box goes before the samples, so a player can start before the whole file has
//! arrived; the caller writes the samples first and moves them up once the movie box's size is
//! known, or knows where they will start.

use pieria_core::Error;

use crate::boxes::Writer;
use crate::init::{TrackSetup, check, movie_header, trak};

/// The most bytes of samples in one chunk, as ffmpeg's muxer gathers them.
const CHUNK: u64 = 1 << 20;

/// A tag of the file, in the movie's user data, as ffmpeg's `ipod` muxer writes the names of
/// its metadata.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Tag {
    /// Text, such as `*b"\xA9nam"` for the title.
    Text([u8; 4], String),
    /// A number and a total, 0 where unknown: `trkn` for the track, `disk` for the disc.
    Position([u8; 4], u16, u16),
    /// A yes or no: `cpil` for a compilation.
    Flag([u8; 4], bool),
}

/// An audio file's samples: each one's size, all lasting `frame_length` ticks of the track's
/// time scale but the last, which lasts `last_length`, the first `priming` ticks of them an
/// encoder's priming, which the file's edit list skips; and the roll group they all belong to,
/// if any.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Samples<'a> {
    /// Each sample's size in bytes, in order.
    pub sizes: &'a [u32],
    /// How long each sample lasts but the last.
    pub frame_length: u32,
    /// How long the last lasts.
    pub last_length: u32,
    /// Ticks at the start that aren't the audio: an encoder's priming, 0 for none.
    pub priming: u32,
    /// A roll group every sample belongs to: how many samples away the one a decoder must start
    /// from to decode it lies, -1 for the one before, as ffmpeg writes it for AAC, whose frames
    /// overlap. AudioToolbox applies an AAC track's edit list only where it has one
    /// (`docs/observations/m4a-gapless.md`). `None` writes no group.
    pub roll: Option<i16>,
}

impl Samples<'_> {
    /// How long they last together.
    pub fn duration(&self) -> u64 {
        match self.sizes.len() {
            0 => 0,
            n => (n as u64 - 1) * u64::from(self.frame_length) + u64::from(self.last_length),
        }
    }
}

/// The file type box (`ftyp`) of an audio file: brand `M4A `, version 0x200, compatible with
/// `M4A `, `isom` and `iso2`, as ffmpeg writes it.
pub fn audio_file_type() -> Vec<u8> {
    let mut w = Writer::with_capacity(32);
    // Writing a fixed box can't fail.
    let _ = w.boxed(b"ftyp", |w| {
        w.bytes(b"M4A ");
        w.u32(0x200);
        w.bytes(b"M4A isomiso2");
        Ok(())
    });
    w.into_bytes()
}

/// The movie box (`moov`) of an audio file of one `track`, whose `samples` lie one after
/// another from the file's byte `data_at`, with `tags`. The movie's time scale is the track's,
/// as ffmpeg writes it, and the movie lasts as long as the audio after its priming.
pub fn audio_movie(
    track: &TrackSetup,
    samples: &Samples<'_>,
    data_at: u64,
    tags: &[Tag],
) -> Result<Vec<u8>, Error> {
    check(std::slice::from_ref(track))?;
    let duration = samples.duration();
    let skip = u64::from(samples.priming).min(duration);
    let mut w = Writer::with_capacity(1024 + samples.sizes.len() * 4);
    w.boxed(b"moov", |w| {
        movie_header(
            w,
            std::slice::from_ref(track),
            track.timescale,
            duration - skip,
        )?;
        trak(w, track, (duration, skip, 0), track.timescale, |w| {
            tables(w, samples, data_at)
        })?;
        if tags.is_empty() {
            return Ok(());
        }
        w.boxed(b"udta", |w| user_data(w, tags))
    })?;
    Ok(w.into_bytes())
}

/// The sample tables: durations (`stts`), chunks of up to [`CHUNK`] bytes (`stsc`), sizes
/// (`stsz`) and the chunks' offsets (`stco`, or `co64` past 32 bits).
fn tables(w: &mut Writer, samples: &Samples<'_>, data_at: u64) -> Result<(), Error> {
    let n = samples.sizes.len();
    w.full(b"stts", 0, 0, |w| {
        let whole = n.saturating_sub(1) as u32;
        let mut entries = Vec::with_capacity(2);
        if whole > 0 {
            entries.push((whole, samples.frame_length));
        }
        if n > 0 {
            entries.push((1, samples.last_length));
        }
        w.u32(entries.len() as u32);
        for (count, length) in entries {
            w.u32(count);
            w.u32(length);
        }
        Ok(())
    })?;
    let chunks = chunks(samples.sizes, data_at);
    w.full(b"stsc", 0, 0, |w| {
        // A run of chunks holding the same count of samples is one entry.
        let at = w.len();
        w.u32(0);
        let mut entries = 0u32;
        let mut last = None;
        for (i, &(_, count)) in chunks.iter().enumerate() {
            if last != Some(count) {
                w.u32(i as u32 + 1);
                w.u32(count);
                w.u32(1); // the sample description
                entries += 1;
                last = Some(count);
            }
        }
        w.patch_u32(at, entries);
        Ok(())
    })?;
    w.full(b"stsz", 0, 0, |w| {
        w.u32(0); // no common size
        w.u32(n as u32);
        for &size in samples.sizes {
            w.u32(size);
        }
        Ok(())
    })?;
    let wide = chunks
        .last()
        .is_some_and(|&(at, _)| at > u64::from(u32::MAX));
    w.full(if wide { b"co64" } else { b"stco" }, 0, 0, |w| {
        w.u32(chunks.len() as u32);
        for &(at, _) in &chunks {
            if wide {
                w.u64(at);
            } else {
                w.u32(at as u32);
            }
        }
        Ok(())
    })?;
    match samples.roll {
        Some(roll) => roll_group(w, roll, n as u32),
        None => Ok(()),
    }
}

/// The roll group of `count` samples, as ffmpeg writes it after the chunk offsets: a group
/// description (`sgpd`, version 1) of type `roll` with entries of 2 bytes, one entry holding
/// `roll`, then the samples' groups (`sbgp`): one run of all of them in group 1.
pub(crate) fn roll_group(w: &mut Writer, roll: i16, count: u32) -> Result<(), Error> {
    w.full(b"sgpd", 1, 0, |w| {
        w.bytes(b"roll");
        w.u32(2);
        w.u32(1);
        w.u16(roll as u16);
        Ok(())
    })?;
    w.full(b"sbgp", 0, 0, |w| {
        w.bytes(b"roll");
        w.u32(1);
        w.u32(count);
        w.u32(1);
        Ok(())
    })
}

/// Each chunk's offset and count of samples: samples gathered while they come to no more than
/// [`CHUNK`] bytes, and always at least one.
fn chunks(sizes: &[u32], data_at: u64) -> Vec<(u64, u32)> {
    let mut out: Vec<(u64, u32)> = Vec::new();
    let (mut at, mut filled) = (data_at, 0u64);
    for &size in sizes {
        let size = u64::from(size);
        match out.last_mut() {
            Some((_, count)) if filled + size <= CHUNK => *count += 1,
            _ => {
                out.push((at, 1));
                filled = 0;
            }
        }
        filled += size;
        at += size;
    }
    out
}

/// The user data's metadata (`meta`): a handler of type `mdir` from `appl`, then the tags'
/// list (`ilst`), each tag a box of its name holding a `data` box: a type (1 for text, 21 for
/// a flag, 0 for a position), a locale of 0, then the value.
fn user_data(w: &mut Writer, tags: &[Tag]) -> Result<(), Error> {
    w.full(b"meta", 0, 0, |w| {
        w.full(b"hdlr", 0, 0, |w| {
            w.zeros(4);
            w.bytes(b"mdirappl");
            w.zeros(9);
            Ok(())
        })?;
        w.boxed(b"ilst", |w| {
            for tag in tags {
                let (name, kind) = match tag {
                    Tag::Text(name, _) => (name, 1),
                    Tag::Flag(name, _) => (name, 21),
                    Tag::Position(name, ..) => (name, 0),
                };
                w.boxed(name, |w| {
                    w.boxed(b"data", |w| {
                        w.u32(kind);
                        w.u32(0); // locale
                        match tag {
                            Tag::Text(_, text) => w.bytes(text.as_bytes()),
                            Tag::Flag(_, on) => w.bytes(&[u8::from(*on)]),
                            Tag::Position(_, number, total) => {
                                w.u16(0);
                                w.u16(*number);
                                w.u16(*total);
                                w.u16(0);
                            }
                        }
                        Ok(())
                    })
                })?;
            }
            Ok(())
        })
    })
}

#[cfg(test)]
mod tests;
