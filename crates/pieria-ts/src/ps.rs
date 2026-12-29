//! Reading MPEG program streams, `.mpg`, `.mpeg` and `.vob`: the other form ITU-T H.222.0 gives
//! a program, made of packs of whole PES packets rather than of transport packets.
//!
//! [`read`] walks the start of the file for its streams, each with its first packets and first
//! presentation time, and the end for each stream's latest. [`each_chunk`] walks one stream's
//! packets, and [`each_picture`] an MPEG-2 video stream's frames. A program stream carries no
//! list of its streams that every file has, so a stream is known from its first packet. DVD's numbering of the streams it puts in private stream 1 is
//! read as observed (`docs/observations/program-stream.md`).
//!
//! Times come out on one timeline, in 90 kHz ticks: on across the 33-bit clock's wrap, and on
//! where the clock starts again, as in program streams joined end to end
//! ([`ProgramStream::time`]).
//!
//! MPEG-1's system streams, whose packs and packets have headers of their own, are read as observed
//! (`docs/observations/mpeg1.md`). Scrambled streams, as copy-protected DVDs have, are refused.

use std::ops::ControlFlow;

use pieria_core::{Error, Limits, Source, read_exact_at};

use crate::Payload;

mod clock;
mod pictures;
mod units;

use clock::{Clock, Piece};
pub use pictures::{
    Picture, each_picture, each_picture_at, each_picture_from, each_picture_header, keyframe_before,
};
use units::{Mark, Packet, Unit, walk};

/// How far into the file [`read`] looks for streams.
const HEAD: u64 = 8 * 1024 * 1024;
/// How far from the end it looks for each stream's last time.
const TAIL: u64 = 4 * 1024 * 1024;
/// How far into the file [`each_early_video`] goes: seconds of video at any rate MPEG-2 allows.
const EARLY: u64 = 16 * 1024 * 1024;
/// How many of each stream's first packets are kept.
const FIRST: usize = 8;

/// The ID of the stream of DVD's navigation packets, in private stream 2.
pub const NAVIGATION: u16 = 0x1BF;

/// A program stream's streams and its timeline.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProgramStream {
    /// The streams, in the order their first packets come, after them those ffprobe lists none
    /// for, so that the others have its places.
    pub streams: Vec<Stream>,
    /// Where the clock starts, and starts again.
    pieces: Vec<Piece>,
    /// Whether private stream 1 is AC-3 alone, without DVD's numbers.
    bare_ac3: bool,
}

/// One stream of a program stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stream {
    /// Its number, as ffprobe gives it: 0x100 and its PES stream ID (0x1E0 to 0x1EF video, 0x1C0
    /// to 0x1DF audio, [`NAVIGATION`]), or in private stream 1 its number there, the packets'
    /// first byte (0x20 to 0x3F subpictures, 0x80 to 0x87 AC-3, 0x88 to 0x8F DTS, 0xA0 to 0xAF
    /// LPCM). Private stream 1 that is AC-3 without a number has 0x80.
    pub id: u16,
    /// Its first presentation time, in ticks of the timeline.
    pub first_pts: Option<i64>,
    /// Its latest presentation time near the end of the file, in ticks of the timeline. Frames
    /// that start in a packet after its first carry no time of their own, so they aren't counted.
    pub last_pts: Option<i64>,
    /// How many bytes of data the packet with that time holds.
    pub last_len: usize,
    /// Its first packets, up to 8, their times as stored. The first starts with the first frame
    /// that starts in it, where DVD's header says which that is.
    pub first: Vec<Payload>,
}

/// One PES packet of a stream, lent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Chunk<'a> {
    /// Where the packet starts in the file.
    pub offset: u64,
    /// The presentation time of the first frame that starts in it, in ticks of the timeline.
    pub pts: Option<i64>,
    /// That frame's decode time, in ticks of the timeline, if it differs.
    pub dts: Option<i64>,
    /// The elementary stream's data, after DVD's headers in private stream 1 but for LPCM's own
    /// three bytes.
    pub data: &'a [u8],
    /// Where in `data` the first frame that starts in it does, where DVD's header says.
    pub frame_at: Option<usize>,
    /// Whether the clock started again since the stream's packet before, however little it went
    /// back: this packet's data doesn't go on from that one's.
    pub restarts: bool,
}

impl ProgramStream {
    /// The time `ticks`, stored in the packet at `offset` of the file, on the timeline: counted
    /// on from the file's first time across the clock's wrap, and from the end of what came
    /// before where the clock starts again. A file that starts within the clock's last minute
    /// starts below zero, as ffprobe counts it.
    pub fn time(&self, offset: u64, ticks: u64) -> i64 {
        clock::time(&self.pieces, offset, ticks)
    }

    /// Whether the clock was seen to start again, as where program streams are joined.
    pub fn restarts(&self) -> bool {
        self.pieces.iter().any(|p| p.restarts > 0)
    }
}

/// Whether a file that starts with `start` is a program stream, or MPEG-1's system stream.
pub fn starts(start: [u8; 4]) -> bool {
    start == [0, 0, 1, units::PACK]
}

/// How many bytes the pack header, or where another unit has just ended (`in_step`) any header
/// or packet, that `data` starts with takes by its own word; `None` where none starts.
pub fn unit_len(data: &[u8], in_step: bool) -> Option<usize> {
    units::length(data, in_step)
}

/// Reads the program stream in `source`, within `limits`.
pub fn read<S: Source + ?Sized>(source: &S, limits: &Limits) -> Result<ProgramStream, Error> {
    let mut start = [0; 5];
    read_exact_at(source, 0, &mut start)?;
    match start {
        // MPEG-1's packs have 0010 where H.222.0's have 01.
        [0, 0, 1, units::PACK, b] if b >> 4 == 0b0010 => {}
        [0, 0, 1, units::PACK, b] if b >> 6 == 0b01 => {}
        _ => {
            return Err(Error::Invalid {
                at: 0,
                what: "not a program stream: no pack at the start",
            });
        }
    }
    // One packet that starts with a frame says it of all of them, those before it too.
    let (bare_ac3, (mut found, clock)) = match head(source, limits, false)? {
        Some(read) => (false, read),
        None => (true, head(source, limits, true)?.unwrap_or_default()),
    };
    let pieces = clock.pieces(source, HEAD)?;
    // Each stream's number, latest time and that packet's length.
    let mut last: Vec<(u16, i64, usize)> = Vec::new();
    if let Some(size) = source.size() {
        walk(source, size.saturating_sub(TAIL), u64::MAX, |unit, at| {
            let Unit::Packet(p) = unit else {
                return Ok(ControlFlow::Continue(()));
            };
            let p = p.bare(bare_ac3);
            if at >= HEAD {
                // A stream first seen here, as late subtitles are, comes after the others.
                found.packet(&p, at, limits)?;
            }
            if let Some(pts) = p.pts {
                let t = clock::time(&pieces, at, pts);
                match last.iter_mut().find(|l| l.0 == p.id) {
                    Some(l) if t <= l.1 => {}
                    Some(l) => *l = (p.id, t, p.data.len()),
                    None => last.push((p.id, t, p.data.len())),
                }
            }
            Ok(ControlFlow::Continue(()))
        })?;
    }
    if found.streams.is_empty() {
        return Err(Error::Invalid {
            at: 0,
            what: "a program stream without streams near its start",
        });
    }
    let streams = found.streams.into_iter().map(|(first_pts, mut s)| {
        s.first_pts = first_pts.map(|(at, pts)| clock::time(&pieces, at, pts));
        if let Some(&(_, t, len)) = last.iter().find(|l| l.0 == s.id) {
            (s.last_pts, s.last_len) = (Some(t), len);
        }
        s
    });
    let (mut streams, unlisted): (Vec<_>, Vec<_>) = streams.partition(|s| is_listed(s.id));
    streams.extend(unlisted);
    Ok(ProgramStream {
        streams,
        pieces,
        bare_ac3,
    })
}

/// Reads the start of the file for its streams and its clock's restarts. None where private
/// stream 1 turns out to be AC-3 without DVD's numbers, and wasn't read so (`bare_ac3`).
fn head<S: Source + ?Sized>(
    source: &S,
    limits: &Limits,
    bare_ac3: bool,
) -> Result<Option<(Found, Clock)>, Error> {
    let mut found = Found::default();
    let mut clock = Clock::default();
    let mut other = false;
    walk(source, 0, HEAD, |unit, at| {
        match unit {
            Unit::Pack(scr) => clock.pack(Mark { at, scr }),
            Unit::Packet(p) => {
                if !bare_ac3 && p.is_bare_ac3() {
                    other = true;
                    return Ok(ControlFlow::Break(()));
                }
                let p = p.bare(bare_ac3);
                found.packet(&p, at, limits)?;
                if let Some(pts) = p.pts {
                    clock.time(p.id, pts);
                }
            }
            Unit::Other => {}
        }
        Ok(ControlFlow::Continue(()))
    })?;
    Ok((!other).then_some((found, clock)))
}

/// Whether ffprobe lists a stream for `id`: all but for some numbers in private stream 1.
fn is_listed(id: u16) -> bool {
    !matches!(id, 0..=0x1F | 0x40..=0x48 | 0x4A..=0x68 | 0x6A..=0x7F | 0x90..=0x97 | 0xD0..=0xFF)
}

/// Calls `each` with every PES packet of stream `id`, in file order, until the file ends or
/// `each` says to stop. A scrambled packet ends the walk as unsupported.
pub fn each_chunk<S: Source + ?Sized>(
    source: &S,
    ps: &ProgramStream,
    id: u16,
    each: impl FnMut(&Chunk<'_>) -> Result<ControlFlow<()>, Error>,
) -> Result<(), Error> {
    chunks(source, ps, id, 0, each)
}

/// [`each_chunk`] from a place in the file from which on, as its clock references tell, all
/// that's shown at `from` ticks of the timeline or later comes. The caller checks the times it
/// gets: a muxer that kept its clock badly can make it start too late.
pub fn each_chunk_from<S: Source + ?Sized>(
    source: &S,
    ps: &ProgramStream,
    id: u16,
    from: i64,
    each: impl FnMut(&Chunk<'_>) -> Result<ControlFlow<()>, Error>,
) -> Result<(), Error> {
    let start = clock::before(source, &ps.pieces, from)?;
    chunks(source, ps, id, start, each)
}

/// [`each_chunk`] from the first pack at or after byte `start`.
fn chunks<S: Source + ?Sized>(
    source: &S,
    ps: &ProgramStream,
    id: u16,
    start: u64,
    mut each: impl FnMut(&Chunk<'_>) -> Result<ControlFlow<()>, Error>,
) -> Result<(), Error> {
    let mut joins = Joins::default();
    walk(source, start, u64::MAX, |unit, at| {
        let p = match unit {
            Unit::Pack(scr) => {
                joins.pack(scr);
                return Ok(ControlFlow::Continue(()));
            }
            Unit::Packet(p) => p.bare(ps.bare_ac3),
            Unit::Other => return Ok(ControlFlow::Continue(())),
        };
        if p.id != id {
            return Ok(ControlFlow::Continue(()));
        }
        p.refuse_scrambled(at)?;
        let restarts = clock::piece(&ps.pieces, at).map_or(0, |piece| piece.restarts);
        each(&Chunk {
            restarts: joins.packet(restarts, p.pts),
            ..chunk(ps, &p, at)
        })
    })
}

/// Calls `each` with the number and data of every packet of a video stream that starts in the
/// first 16 MiB of the file, until it says to stop: for a stream's headers, where its first
/// packets don't hold them.
pub fn each_early_video<S: Source + ?Sized>(
    source: &S,
    mut each: impl FnMut(u16, &[u8]) -> ControlFlow<()>,
) -> Result<(), Error> {
    walk(source, 0, EARLY, |unit, at| match unit {
        Unit::Packet(p) if (0x1E0..=0x1EF).contains(&p.id) => {
            p.refuse_scrambled(at)?;
            Ok(each(p.id, p.data))
        }
        _ => Ok(ControlFlow::Continue(())),
    })
}

/// Packet `p`, which starts at byte `at`, with its times on the timeline.
fn chunk<'a>(ps: &ProgramStream, p: &Packet<'a>, at: u64) -> Chunk<'a> {
    Chunk {
        offset: at,
        pts: p.pts.map(|t| ps.time(at, t)),
        dts: p.dts.map(|t| ps.time(at, t)),
        data: p.data,
        frame_at: p.frame_at,
        restarts: false,
    }
}

/// Tells whether one stream's packets go on from one another. The timeline takes a clock that
/// goes back a little as going on; but where the stream's time doesn't go forward either, two
/// files were joined.
#[derive(Default)]
struct Joins {
    /// The last pack's clock reference, and whether one went back since the last packet.
    scr: Option<u64>,
    back: bool,
    /// The last packet's piece and stored time.
    last: Option<(usize, Option<u64>)>,
}

impl Joins {
    fn pack(&mut self, scr: u64) {
        self.back |= self.scr.is_some_and(|last| clock::ahead(last, scr) < 0);
        self.scr = Some(scr);
    }

    /// Whether the next packet, in the piece after `restarts` restarts, comes after a join.
    fn packet(&mut self, restarts: usize, pts: Option<u64>) -> bool {
        let back = std::mem::take(&mut self.back);
        let Some((before, last)) = self.last.replace((restarts, pts)) else {
            return false;
        };
        let halts = |(last, pts)| clock::ahead(last, pts) <= 0;
        before != restarts || back && last.zip(pts).is_some_and(halts)
    }
}

/// The streams found so far, each with where its first time was stored and the time.
#[derive(Default)]
struct Found {
    streams: Vec<(Option<(u64, u64)>, Stream)>,
}

impl Found {
    fn packet(&mut self, p: &Packet<'_>, at: u64, limits: &Limits) -> Result<(), Error> {
        p.refuse_scrambled(at)?;
        let place = match self.streams.iter().position(|(_, s)| s.id == p.id) {
            Some(place) => place,
            None => {
                let count = u64::try_from(self.streams.len()).unwrap_or(u64::MAX);
                limits.elements(count.saturating_add(1), at)?;
                self.streams.push((
                    None,
                    Stream {
                        id: p.id,
                        first_pts: None,
                        last_pts: None,
                        last_len: 0,
                        first: Vec::new(),
                    },
                ));
                self.streams.len() - 1
            }
        };
        let Some((first_pts, stream)) = self.streams.get_mut(place) else {
            return Ok(());
        };
        if first_pts.is_none() {
            *first_pts = p.pts.map(|pts| (at, pts));
        }
        if stream.first.len() < FIRST {
            let from = match p.frame_at {
                Some(frame) if stream.first.is_empty() => frame,
                _ => 0,
            };
            stream.first.push(Payload {
                pid: p.id,
                offset: at,
                pts: p.pts,
                dts: p.dts,
                data: p.data.get(from..).unwrap_or(p.data).to_vec(),
            });
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
