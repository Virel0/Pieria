//! Walking a file's transport packets: from the start for its tables and first times, from the
//! end for its last times, or all the way for one stream's random access points.

use std::collections::HashMap;
use std::ops::ControlFlow;

use pieria_core::{Error, Limits, Source};

use crate::packet::{self, PACKET, Packet, SYNC};
use crate::psi::{self, Assembler};
use crate::{AccessPoint, Program, Stream, TransportStream, pes};

/// How far into the file [`read`] looks for the tables and each stream's first time.
const HEAD: u64 = 16 * 1024 * 1024;
/// How far from the end it looks for each stream's last time.
const TAIL: u64 = 4 * 1024 * 1024;
/// How many packets are read from the source at once.
const BLOCK: usize = 512;
/// How many packets must follow one another where they're looked for after a gap.
const IN_A_ROW: usize = 3;

/// Reads the transport stream in `source`, within `limits`.
pub fn read<S: Source + ?Sized>(source: &S, limits: &Limits) -> Result<TransportStream, Error> {
    let mut start = [0; 3 * (PACKET + 4)];
    let have = fill(source, 0, &mut start)?;
    let (size, prefix) =
        packet::framing(start.get(..have).unwrap_or(&[])).ok_or(Error::Invalid {
            at: 0,
            what: "not a transport stream: no run of sync bytes at the start",
        })?;
    let framing = Framing { size, prefix };
    let mut tables = Tables::default();
    walk(source, framing, 0, HEAD, |p, at| tables.head(p, at, limits))?;
    let mut ts = tables.finish()?;
    ts.packet_size = framing.size as u64;
    ts.prefix = framing.prefix as u64;
    if let Some(total) = source.size() {
        let from = total.saturating_sub(TAIL) / ts.packet_size * ts.packet_size;
        walk(source, framing, from, u64::MAX, |p, _| {
            if let (Some(pts), _) = start_times(&p)
                && let Some(stream) = find(&mut ts, p.pid)
            {
                stream.last_pts = Some(latest(stream, pts));
            }
            Ok(ControlFlow::Continue(()))
        })?;
    }
    Ok(ts)
}

/// Every random access point of stream `pid`: packets that start a PES packet and whose
/// adaptation field marks them as random access, in file order, within `limits`.
pub fn random_access_points<S: Source + ?Sized>(
    source: &S,
    ts: &TransportStream,
    pid: u16,
    limits: &Limits,
) -> Result<Vec<AccessPoint>, Error> {
    let framing = Framing::of(ts);
    let mut points = Vec::new();
    walk(source, framing, 0, u64::MAX, |p, at| {
        if p.pid == pid && p.unit_start && p.random_access {
            let count = u64::try_from(points.len())
                .unwrap_or(u64::MAX)
                .saturating_add(1);
            limits.elements(count, at)?;
            let (pts, dts) = start_times(&p);
            points.push(AccessPoint {
                offset: at,
                pts,
                dts,
            });
        }
        Ok(ControlFlow::Continue(()))
    })?;
    Ok(points)
}

/// Every access point of stream `pid` where its PES packets show one: those whose packet marks
/// a random access point, and those whose first `head` bytes of data `is_key` says start one, as
/// a codec's own headers tell. Each packet's head is looked at once and dropped, so only the
/// points are kept, within `limits`. Walks the whole file.
pub fn access_points_where<S: Source + ?Sized>(
    source: &S,
    ts: &TransportStream,
    pid: u16,
    head: usize,
    limits: &Limits,
    mut is_key: impl FnMut(&[u8]) -> bool,
) -> Result<Vec<AccessPoint>, Error> {
    let mut points = Vec::new();
    // The packet being gathered: its point, whether its transport packet marked it, its head.
    let mut open: Option<(AccessPoint, bool, Vec<u8>)> = None;
    let mut finish = |open: &mut Option<(AccessPoint, bool, Vec<u8>)>,
                      points: &mut Vec<AccessPoint>,
                      at: u64|
     -> Result<(), Error> {
        if let Some((point, marked, data)) = open.take()
            && (marked || is_key(&data))
        {
            let count = u64::try_from(points.len()).unwrap_or(u64::MAX);
            limits.elements(count.saturating_add(1), at)?;
            points.push(point);
        }
        Ok(())
    };
    walk(source, Framing::of(ts), 0, u64::MAX, |p, at| {
        if p.pid != pid || p.scrambled {
            return Ok(ControlFlow::Continue(()));
        }
        if p.unit_start {
            finish(&mut open, &mut points, at)?;
            let (pts, dts) = start_times(&p);
            let data = pes::data_start(p.payload)
                .and_then(|(start, _)| p.payload.get(start..))
                .unwrap_or_default();
            let mut gathered = Vec::with_capacity(head);
            gathered.extend_from_slice(data.get(..head.min(data.len())).unwrap_or_default());
            open = Some((
                AccessPoint {
                    offset: at,
                    pts,
                    dts,
                },
                p.random_access,
                gathered,
            ));
        } else if let Some((_, _, gathered)) = open.as_mut()
            && gathered.len() < head
        {
            let room = head - gathered.len();
            gathered.extend_from_slice(
                p.payload
                    .get(..room.min(p.payload.len()))
                    .unwrap_or_default(),
            );
        }
        Ok(ControlFlow::Continue(()))
    })?;
    finish(&mut open, &mut points, u64::MAX)?;
    Ok(points)
}

/// How many packets [`first_pts_between`] reads at once: a few kilobytes, as a stream's next
/// PES packet start is seldom further.
const LOOK: usize = 32;

/// The presentation time of stream `pid`'s first PES packet that starts in the transport packets
/// starting within `bytes` of the file (`bytes.start` inside a packet stands for its start), read a
/// few packets at a time: for finding where a time lies in the file by bisection.
pub fn first_pts_between<S: Source + ?Sized>(
    source: &S,
    ts: &TransportStream,
    pid: u16,
    bytes: std::ops::Range<u64>,
) -> Result<Option<u64>, Error> {
    let framing = Framing::of(ts);
    let from = framing.packet_at(source, bytes.start)?;
    let mut found = None;
    walk_by(source, (framing, LOOK), from, bytes.end, |p, _| {
        if p.pid == pid {
            found = start_times(&p).0;
        }
        Ok(match found {
            Some(_) => ControlFlow::Break(()),
            None => ControlFlow::Continue(()),
        })
    })?;
    Ok(found)
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Framing {
    size: usize,
    prefix: usize,
}

impl Framing {
    /// The framing of a stream already read.
    pub(crate) fn of(ts: &TransportStream) -> Self {
        Self {
            size: usize::try_from(ts.packet_size).unwrap_or(PACKET),
            prefix: usize::try_from(ts.prefix).unwrap_or(0),
        }
    }

    /// Whether `bytes` start with a packet's prefix and sync byte.
    fn starts(self, bytes: &[u8]) -> bool {
        bytes.get(self.prefix) == Some(&SYNC)
    }

    /// Whether a packet starts `at` in `block`, or the block ends before that shows.
    fn in_step(self, block: &[u8], at: usize) -> bool {
        block.get(at + self.prefix).is_none_or(|&b| b == SYNC)
    }

    /// Whether [`IN_A_ROW`] packets follow one another from the start of `bytes`.
    fn runs(self, bytes: &[u8]) -> bool {
        (0..IN_A_ROW).all(|i| bytes.get(i * self.size + self.prefix) == Some(&SYNC))
    }

    /// The first place from `from` on where [`IN_A_ROW`] packets follow one another in `block`,
    /// or the first where the block ends before that shows.
    fn find(self, block: &[u8], from: usize) -> usize {
        let last = block
            .len()
            .saturating_sub((IN_A_ROW - 1) * self.size + self.prefix)
            .max(from);
        (from..last)
            .find(|&at| block.get(at..).is_some_and(|b| self.runs(b)))
            .unwrap_or(last)
    }

    /// Where the packet at byte `at` of `source` starts: there, where packets follow one another
    /// from there on, or else the last multiple of a packet's length before it.
    pub(crate) fn packet_at<S: Source + ?Sized>(self, source: &S, at: u64) -> Result<u64, Error> {
        let size = self.size.max(1) as u64;
        if at.is_multiple_of(size) {
            return Ok(at);
        }
        let mut start = vec![0; IN_A_ROW * self.size];
        let have = fill(source, at, &mut start)?;
        let runs = start.get(..have).is_some_and(|b| self.runs(b));
        Ok(if runs { at } else { at / size * size })
    }
}

/// Calls `each` with every packet whose start lies between `from` and `to` (and the offset of
/// its first byte, prefix included), until it says to stop. Packets that have lost their sync
/// byte are stepped over, as a damaged recording may hold some; where bytes were lost or added,
/// the packets are found again after them.
pub(crate) fn walk<S: Source + ?Sized>(
    source: &S,
    framing: Framing,
    from: u64,
    to: u64,
    each: impl FnMut(Packet<'_>, u64) -> Result<ControlFlow<()>, Error>,
) -> Result<(), Error> {
    walk_by(source, (framing, BLOCK), from, to, each)
}

/// [`walk`], reading so many packets at once, 4 or more.
fn walk_by<S: Source + ?Sized>(
    source: &S,
    (framing, packets): (Framing, usize),
    from: u64,
    to: u64,
    mut each: impl FnMut(Packet<'_>, u64) -> Result<ControlFlow<()>, Error>,
) -> Result<(), Error> {
    let mut block = vec![0; framing.size * packets];
    let mut at = from;
    loop {
        let have = fill(source, at, &mut block)?;
        let filled = block.get(..have).unwrap_or(&[]);
        let mut read = 0;
        while let Some(raw) = filled.get(read..read + framing.size) {
            let offset = at.saturating_add(read as u64);
            if offset >= to {
                return Ok(());
            }
            let body_at = offset.saturating_add(framing.prefix as u64);
            let body = raw.get(framing.prefix..).unwrap_or(&[]);
            if let Ok(p) = packet::parse(body, body_at) {
                if each(p, offset)?.is_break() {
                    return Ok(());
                }
            } else if !framing.starts(raw) && !framing.in_step(filled, read + framing.size) {
                read = framing.find(filled, read + 1);
                continue;
            }
            read += framing.size;
        }
        if have < block.len() || read == 0 {
            return Ok(());
        }
        at = at.saturating_add(read as u64);
    }
}

/// Fills as much of `buf` from `source` at `at` as the source holds.
pub(crate) fn fill<S: Source + ?Sized>(
    source: &S,
    at: u64,
    buf: &mut [u8],
) -> Result<usize, Error> {
    let mut have = 0;
    while let Some(rest) = buf.get_mut(have..).filter(|r| !r.is_empty()) {
        let offset = at.saturating_add(have as u64);
        match source.read_at(offset, rest) {
            Ok(0) => break,
            Ok(n) => have += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => {
                return Err(Error::Read {
                    at: offset,
                    kind: e.kind(),
                });
            }
        }
    }
    Ok(have)
}

/// A PES packet's start times, if this packet starts one.
fn start_times(p: &Packet<'_>) -> (Option<u64>, Option<u64>) {
    if p.unit_start && !p.scrambled {
        pes::timestamps(p.payload)
    } else {
        (None, None)
    }
}

/// The later of `pts` and the stream's last time so far. Frames stored out of display order mean
/// the last packet in the file isn't always the last shown, so the latest time seen is kept;
/// times are compared by how far past the first they are, so a wrapped clock still compares,
/// and a frame shown before the first packet's (a B-frame stored after it) counts as earlier.
fn latest(stream: &Stream, pts: u64) -> u64 {
    let since_first = |t: u64| {
        let ahead = t.wrapping_sub(stream.first_pts.unwrap_or(0)) & ((1 << 33) - 1);
        i64::try_from(ahead).unwrap_or(0) - if ahead >= 1 << 32 { 1 << 33 } else { 0 }
    };
    match stream.last_pts {
        Some(last) if since_first(last) >= since_first(pts) => last,
        _ => pts,
    }
}

fn find(ts: &mut TransportStream, pid: u16) -> Option<&mut Stream> {
    ts.programs
        .iter_mut()
        .flat_map(|p| p.streams.iter_mut())
        .find(|s| s.pid == pid)
}

/// What the walk from the start has found so far.
#[derive(Default)]
struct Tables {
    pat: Assembler,
    programs: Option<Vec<(u16, u16)>>,
    maps: HashMap<u16, Assembler>,
    found: Vec<Program>,
    streams: HashMap<u16, (usize, usize)>,
}

impl Tables {
    /// Takes in one packet from the start of the file; stops once every program's map and
    /// every stream's first time are in.
    fn head(&mut self, p: Packet<'_>, at: u64, limits: &Limits) -> Result<ControlFlow<()>, Error> {
        if p.pid == 0 && self.programs.is_none() {
            if let Some(section) = self.pat.push(p.payload, p.unit_start) {
                let programs = psi::programs(&section, at)?;
                limits.elements(programs.len() as u64, at)?;
                self.maps = programs
                    .iter()
                    .map(|&(_, pid)| (pid, Assembler::default()))
                    .collect();
                self.programs = Some(programs);
            }
        } else if let Some(assembler) = self.maps.get_mut(&p.pid) {
            if let Some(section) = assembler.push(p.payload, p.unit_start) {
                self.maps.remove(&p.pid);
                self.map(&section, p.pid, at, limits)?;
            }
        } else if let Some(&(program, stream)) = self.streams.get(&p.pid) {
            if p.scrambled {
                return Err(Error::Unsupported {
                    at,
                    what: "a scrambled (encrypted) stream",
                });
            }
            let stream = self
                .found
                .get_mut(program)
                .and_then(|prog| prog.streams.get_mut(stream));
            if let (Some(stream), (Some(pts), _)) = (stream, start_times(&p)) {
                stream.first_pts.get_or_insert(pts);
            }
        }
        let done = self.programs.is_some()
            && self.maps.is_empty()
            && self
                .found
                .iter()
                .flat_map(|p| &p.streams)
                .all(|s| s.first_pts.is_some());
        Ok(if done {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        })
    }

    /// Takes in a program map read whole from stream `pid`.
    fn map(&mut self, section: &[u8], pid: u16, at: u64, limits: &Limits) -> Result<(), Error> {
        let (clock_pid, listed) = psi::program_map(section, at)?;
        let number = self
            .programs
            .iter()
            .flatten()
            .find(|(_, map)| *map == pid)
            .map_or(0, |(n, _)| *n);
        let program = self.found.len();
        let mut streams = Vec::new();
        for (i, l) in listed.into_iter().enumerate() {
            limits.elements(self.streams.len() as u64 + 1, at)?;
            self.streams.insert(l.pid, (program, i));
            streams.push(Stream {
                pid: l.pid,
                stream_type: l.stream_type,
                language: psi::language(&l.descriptors),
                registration: psi::registration(&l.descriptors),
                descriptors: l.descriptors,
                first_pts: None,
                last_pts: None,
            });
        }
        self.found.push(Program {
            number,
            map_pid: pid,
            clock_pid,
            streams,
        });
        Ok(())
    }

    /// The programs found, in the order the association table lists them.
    fn finish(mut self) -> Result<TransportStream, Error> {
        let Some(order) = self.programs.filter(|_| !self.found.is_empty()) else {
            return Err(Error::Invalid {
                at: 0,
                what: "no program association table or program map near the start",
            });
        };
        let rank = |p: &Program| order.iter().position(|&(_, pid)| pid == p.map_pid);
        self.found.sort_by_key(rank);
        Ok(TransportStream {
            packet_size: 0,
            prefix: 0,
            programs: self.found,
        })
    }
}

#[cfg(test)]
mod tests;
