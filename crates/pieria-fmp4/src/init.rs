//! The init segment: a file type box and a movie box whose tracks have empty sample tables, with
//! a movie extends box saying their samples come in fragments. The movie, track, media and
//! handler headers follow Apple's QuickTime File Format; the file type's brands and the movie
//! extends box, which only ISO's paid standard defines, are written as observed in ffmpeg's HLS
//! fMP4 output (`docs/observations/fmp4-writing.md`).

use pieria_core::Error;

use crate::boxes::Writer;
use crate::entry::{ExtraBox, SampleEntry};

/// A track of the init segment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrackSetup {
    /// Its ID, unique and not 0. Fragments name the track by it.
    pub id: u32,
    /// Ticks per second of its media's time: the unit of its fragments' times and durations.
    pub timescale: u32,
    /// Its language, as three lowercase ISO 639-2/T letters such as `*b"fra"`; None writes
    /// `und` (undetermined).
    pub language: Option<[u8; 3]>,
    /// How its samples are coded.
    pub entry: SampleEntry,
    /// Boxes to add to its sample description after the codec's configuration.
    pub extra: Vec<ExtraBox>,
}

/// The movie's own time scale. Every duration in the init segment is 0, so it only needs to be
/// valid; ffmpeg writes 1000.
const MOVIE_TIMESCALE: u32 = 1000;

/// The unity matrix, as QuickTime's headers hold it: 16.16 values, and 2.30 in the last column.
const MATRIX: [u32; 9] = [0x0001_0000, 0, 0, 0, 0x0001_0000, 0, 0, 0, 0x4000_0000];

/// The init segment for `tracks`, in that order.
pub fn init_segment(tracks: &[TrackSetup]) -> Result<Vec<u8>, Error> {
    check(tracks)?;
    let mut w = Writer::with_capacity(1024);
    w.boxed(b"ftyp", |w| {
        w.bytes(b"iso5");
        w.u32(512);
        w.bytes(b"iso5iso6");
        if tracks.iter().any(|t| t.entry.dolby()) {
            w.bytes(b"dby1");
        }
        w.bytes(b"mp41");
        Ok(())
    })?;
    w.boxed(b"moov", |w| {
        movie_header(w, tracks)?;
        for track in tracks {
            trak(w, track)?;
        }
        w.boxed(b"mvex", |w| {
            for track in tracks {
                // The track's defaults: description 1, and no duration, size or flags, which
                // every fragment gives itself.
                w.full(b"trex", 0, 0, |w| {
                    w.u32(track.id);
                    w.u32(1);
                    w.zeros(12);
                    Ok(())
                })?;
            }
            Ok(())
        })
    })?;
    Ok(w.into_bytes())
}

fn check(tracks: &[TrackSetup]) -> Result<(), Error> {
    let invalid = |what| Err(Error::Invalid { at: 0, what });
    if tracks.is_empty() {
        return invalid("an init segment without tracks");
    }
    for (i, track) in tracks.iter().enumerate() {
        if track.id == 0 {
            return invalid("a track ID of 0");
        }
        if tracks.iter().skip(i + 1).any(|t| t.id == track.id) {
            return invalid("two tracks with the same ID");
        }
        if track.timescale == 0 {
            return invalid("a track time scale of zero");
        }
        if track
            .language
            .is_some_and(|l| !l.iter().all(u8::is_ascii_lowercase))
        {
            return invalid("a language that isn't three lowercase letters");
        }
        track.entry.check()?;
    }
    Ok(())
}

/// The movie header (`mvhd`), version 0: no times, as a live stream has none to give.
fn movie_header(w: &mut Writer, tracks: &[TrackSetup]) -> Result<(), Error> {
    let next_id = tracks
        .iter()
        .map(|t| t.id)
        .max()
        .unwrap_or(0)
        .saturating_add(1);
    w.full(b"mvhd", 0, 0, |w| {
        w.zeros(8); // creation and modification times
        w.u32(MOVIE_TIMESCALE);
        w.u32(0); // duration
        w.u32(0x0001_0000); // preferred rate, 1.0
        w.u16(0x0100); // preferred volume, 1.0
        w.zeros(10); // reserved
        matrix(w);
        w.zeros(24); // preview, poster, selection and current times
        w.u32(next_id);
        Ok(())
    })
}

fn matrix(w: &mut Writer) {
    for value in MATRIX {
        w.u32(value);
    }
}

fn trak(w: &mut Writer, track: &TrackSetup) -> Result<(), Error> {
    w.boxed(b"trak", |w| {
        track_header(w, track)?;
        w.boxed(b"mdia", |w| {
            w.full(b"mdhd", 0, 0, |w| {
                w.zeros(8); // creation and modification times
                w.u32(track.timescale);
                w.u32(0); // duration
                w.u16(language(track.language));
                w.u16(0); // quality
                Ok(())
            })?;
            handler(w, &track.entry)?;
            media_information(w, track)
        })
    })
}

/// The track header (`tkhd`), version 0, enabled and in the movie. Audio goes in alternate
/// group 1 at full volume, as ffmpeg writes it.
fn track_header(w: &mut Writer, track: &TrackSetup) -> Result<(), Error> {
    let (group, volume, width, height) = match track.entry {
        SampleEntry::Video { width, height, .. } => (0, 0, width, height),
        SampleEntry::Audio { .. } => (1, 0x0100, 0, 0),
    };
    w.full(b"tkhd", 0, 0x3, |w| {
        w.zeros(8); // creation and modification times
        w.u32(track.id);
        w.zeros(4); // reserved
        w.u32(0); // duration
        w.zeros(8); // reserved
        w.u16(0); // layer
        w.u16(group);
        w.u16(volume);
        w.zeros(2); // reserved
        matrix(w);
        w.u32(u32::from(width) << 16);
        w.u32(u32::from(height) << 16);
        Ok(())
    })
}

/// The handler (`hdlr`), with ffmpeg's names, zero-terminated as MP4 writes them.
fn handler(w: &mut Writer, entry: &SampleEntry) -> Result<(), Error> {
    let (kind, name): (&[u8; 4], &[u8]) = match entry {
        SampleEntry::Video { .. } => (b"vide", b"VideoHandler\0"),
        SampleEntry::Audio { .. } => (b"soun", b"SoundHandler\0"),
    };
    w.full(b"hdlr", 0, 0, |w| {
        w.zeros(4); // component type, 0 in MP4
        w.bytes(kind);
        w.zeros(12); // manufacturer, flags and flags mask
        w.bytes(name);
        Ok(())
    })
}

/// The media information (`minf`): the media's own header, a data reference to this file, and
/// the sample table with its description and empty tables.
fn media_information(w: &mut Writer, track: &TrackSetup) -> Result<(), Error> {
    w.boxed(b"minf", |w| {
        match track.entry {
            SampleEntry::Video { .. } => w.full(b"vmhd", 0, 0x1, |w| {
                w.zeros(8); // graphics mode and colour
                Ok(())
            })?,
            SampleEntry::Audio { .. } => w.full(b"smhd", 0, 0, |w| {
                w.zeros(4); // balance and reserved
                Ok(())
            })?,
        }
        w.boxed(b"dinf", |w| {
            w.full(b"dref", 0, 0, |w| {
                w.u32(1);
                // Flag 1: the data is in this file.
                w.full(b"url ", 0, 0x1, |_| Ok(()))
            })
        })?;
        w.boxed(b"stbl", |w| {
            w.full(b"stsd", 0, 0, |w| {
                w.u32(1);
                track.entry.write(w, &track.extra)
            })?;
            for kind in [b"stts", b"stsc"] {
                w.full(kind, 0, 0, |w| {
                    w.u32(0);
                    Ok(())
                })?;
            }
            w.full(b"stsz", 0, 0, |w| {
                w.zeros(8); // no common size, no samples
                Ok(())
            })?;
            w.full(b"stco", 0, 0, |w| {
                w.u32(0);
                Ok(())
            })
        })
    })
}

/// A media header's language: three letters less 0x60, five bits each.
fn language(code: Option<[u8; 3]>) -> u16 {
    let [a, b, c] = code
        .unwrap_or(*b"und")
        .map(|l| u16::from(l.saturating_sub(0x60) & 0x1F));
    a << 10 | b << 5 | c
}

#[cfg(test)]
mod tests;
