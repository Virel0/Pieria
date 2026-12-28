//! PES packets put together from their transport packets (ITU-T H.222.0, 2.4.3.6): the first
//! few of each stream, which a reader needs to see each stream's codec headers, or every one of
//! one stream, which a decoder needs.

use std::collections::HashMap;
use std::ops::ControlFlow;

use pieria_core::{Error, Limits, Source};

use crate::packet::Packet;
use crate::scan::{Framing, walk};
use crate::{TransportStream, pes};

/// How far into the file [`first_payloads`] looks.
const SCAN: u64 = 32 * 1024 * 1024;

/// One PES packet's elementary stream data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Payload {
    /// Its stream.
    pub pid: u16,
    /// Where its first transport packet starts in the file, prefix included.
    pub offset: u64,
    /// Its presentation time, in 90 kHz ticks.
    pub pts: Option<u64>,
    /// Its decode time, in 90 kHz ticks, if it differs.
    pub dts: Option<u64>,
    /// The elementary stream data it carries, after its PES header.
    pub data: Vec<u8>,
}

/// A PES packet being put together.
struct Open {
    payload: Payload,
    /// Its declared length after its 6-byte start, 0 if unbounded, and how much of it is in.
    declared: usize,
    received: usize,
    /// Whether its first transport packet's adaptation field marks it a random access point.
    marked: bool,
}

impl Open {
    fn complete(&self) -> bool {
        self.declared > 0 && self.received >= self.declared
    }
}

/// The first `per_stream` complete PES packets of every stream `ts` lists, in the order they
/// start in the file, looking no further than the first 32 MiB, within `limits`. A packet is
/// complete when its declared length is in, or when the stream's next packet starts.
/// Scrambled packets are left out.
pub fn first_payloads<S: Source + ?Sized>(
    source: &S,
    ts: &TransportStream,
    per_stream: usize,
    limits: &Limits,
) -> Result<Vec<Payload>, Error> {
    let mut wanted: HashMap<u16, usize> = ts
        .programs
        .iter()
        .flat_map(|p| p.streams.iter().map(|s| (s.pid, per_stream)))
        .collect();
    let mut open: HashMap<u16, Open> = HashMap::new();
    let mut done = Vec::new();
    let framing = Framing::of(ts);
    walk(source, framing, 0, SCAN, |p, at| {
        let Some(left) = wanted.get_mut(&p.pid) else {
            return Ok(ControlFlow::Continue(()));
        };
        if p.scrambled {
            return Ok(ControlFlow::Continue(()));
        }
        if p.unit_start {
            if let Some(o) = open.remove(&p.pid) {
                done.push(o.payload);
            }
            if *left > 0
                && let Some((start, declared)) = pes::data_start(p.payload)
            {
                *left -= 1;
                let (pts, dts) = pes::timestamps(p.payload);
                let data = p.payload.get(start..).unwrap_or_default().to_vec();
                let received = p.payload.len().saturating_sub(6);
                open.insert(
                    p.pid,
                    Open {
                        payload: Payload {
                            pid: p.pid,
                            offset: at,
                            pts,
                            dts,
                            data,
                        },
                        declared,
                        received,
                        marked: p.random_access,
                    },
                );
            }
        } else if let Some(o) = open.get_mut(&p.pid) {
            o.payload.data.extend_from_slice(p.payload);
            o.received = o.received.saturating_add(p.payload.len());
            let held = u64::try_from(o.payload.data.len()).unwrap_or(u64::MAX);
            limits.allocation(held, at)?;
        }
        if open.get(&p.pid).is_some_and(Open::complete)
            && let Some(mut o) = open.remove(&p.pid)
        {
            // A declared length ends the data; anything after it in the packet is stuffing.
            let extra = o.received.saturating_sub(o.declared);
            let keep = o.payload.data.len().saturating_sub(extra);
            o.payload.data.truncate(keep);
            done.push(o.payload);
        }
        let finished = wanted.values().all(|&l| l == 0) && open.is_empty();
        Ok(if finished {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        })
    })?;
    done.sort_by_key(|p| p.offset);
    Ok(done)
}

/// Calls `each` with every PES packet of stream `pid`, in file order, until the file ends or
/// `each` says to stop, within `limits`. A packet is complete when its declared length is in,
/// when the stream's next packet starts, or when the file ends. Scrambled transport packets, and
/// data before the stream's first packet start, are left out. The payload is lent: its buffer is
/// reused for the next.
pub fn each_payload<S: Source + ?Sized>(
    source: &S,
    ts: &TransportStream,
    pid: u16,
    limits: &Limits,
    mut each: impl FnMut(&Payload) -> Result<ControlFlow<()>, Error>,
) -> Result<(), Error> {
    each_payload_between(source, ts, pid, 0..u64::MAX, limits, |p, _| each(p))
}

/// Calls `each` with every PES packet of stream `pid` that starts in the transport packets
/// starting within `bytes` of the file, in file order, as [`each_payload`] does for the whole
/// file: for reading a stretch from a seek point. `bytes.start` is rounded down to a packet's
/// start. The last packet that starts before `bytes.end` is completed from the packets after it.
/// `each` is also told whether the PES packet's first transport packet marks it a random access
/// point, as a muxer marks a keyframe.
pub fn each_payload_between<S: Source + ?Sized>(
    source: &S,
    ts: &TransportStream,
    pid: u16,
    bytes: std::ops::Range<u64>,
    limits: &Limits,
    mut each: impl FnMut(&Payload, bool) -> Result<ControlFlow<()>, Error>,
) -> Result<(), Error> {
    each_payload_of(source, ts, &[pid], bytes, limits, |p, how| {
        each(p, how.marked)
    })
}

/// How a PES packet came.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Arrival {
    /// Whether its first transport packet marks it a random access point.
    pub marked: bool,
    /// Whether transport packets are missing from it, or between it and the next, as their
    /// continuity counters say: data may be lost, or belong to a packet whose start was.
    pub broken: bool,
}

/// One stream's PES packet being put together, and what its next is put together with.
struct Lane {
    pid: u16,
    open: Option<Open>,
    /// The last transport packet's continuity counter.
    counter: Option<u8>,
    broken: bool,
    /// The last packet's buffer, for the next.
    spare: Vec<u8>,
    /// Whether nothing more of the stream is wanted.
    done: bool,
}

impl Lane {
    /// Hands the open packet to `each`.
    fn finish(
        &mut self,
        each: &mut impl FnMut(&Payload, Arrival) -> Result<ControlFlow<()>, Error>,
    ) -> Result<ControlFlow<()>, Error> {
        let Some(mut o) = self.open.take() else {
            // What was lost is of a packet already handed over, or one whose start was lost too.
            self.broken = false;
            return Ok(ControlFlow::Continue(()));
        };
        if o.declared > 0 {
            // A declared length ends the data; anything after it in the packet is stuffing.
            let extra = o.received.saturating_sub(o.declared);
            let keep = o.payload.data.len().saturating_sub(extra);
            o.payload.data.truncate(keep);
        }
        let how = Arrival {
            marked: o.marked,
            broken: std::mem::take(&mut self.broken),
        };
        let flow = each(&o.payload, how);
        self.spare = std::mem::take(&mut o.payload.data);
        flow
    }

    /// Takes in a transport packet of the stream, at byte `at` of the file.
    fn packet(
        &mut self,
        p: &Packet<'_>,
        at: u64,
        limits: &Limits,
        each: &mut impl FnMut(&Payload, Arrival) -> Result<ControlFlow<()>, Error>,
    ) -> Result<ControlFlow<()>, Error> {
        if !p.payload.is_empty() {
            let follows = |last: u8| p.counter == last || p.counter == (last + 1) & 0x0F;
            self.broken |= !self.counter.is_none_or(follows);
            self.counter = Some(p.counter);
        }
        if p.unit_start {
            if self.finish(each)?.is_break() {
                return Ok(ControlFlow::Break(()));
            }
            if let Some((start, declared)) = pes::data_start(p.payload) {
                let (pts, dts) = pes::timestamps(p.payload);
                let mut data = std::mem::take(&mut self.spare);
                data.clear();
                data.extend_from_slice(p.payload.get(start..).unwrap_or_default());
                self.open = Some(Open {
                    payload: Payload {
                        pid: self.pid,
                        offset: at,
                        pts,
                        dts,
                        data,
                    },
                    declared,
                    received: p.payload.len().saturating_sub(6),
                    marked: p.random_access,
                });
            }
        } else if let Some(o) = self.open.as_mut() {
            o.payload.data.extend_from_slice(p.payload);
            o.received = o.received.saturating_add(p.payload.len());
            let held = u64::try_from(o.payload.data.len()).unwrap_or(u64::MAX);
            limits.allocation(held, at)?;
        }
        if self.open.as_ref().is_some_and(Open::complete) {
            return self.finish(each);
        }
        Ok(ControlFlow::Continue(()))
    }
}

/// [`each_payload_between`] for several streams at once, `pids`, each PES packet handed over once
/// it's complete, with how it came.
pub fn each_payload_of<S: Source + ?Sized>(
    source: &S,
    ts: &TransportStream,
    pids: &[u16],
    bytes: std::ops::Range<u64>,
    limits: &Limits,
    mut each: impl FnMut(&Payload, Arrival) -> Result<ControlFlow<()>, Error>,
) -> Result<(), Error> {
    let size = ts.packet_size.max(1);
    let from = bytes.start / size * size;
    let lane = |&pid: &u16| Lane {
        pid,
        open: None,
        counter: None,
        broken: false,
        spare: Vec::new(),
        done: false,
    };
    let mut lanes: Vec<Lane> = pids.iter().map(lane).collect();
    let mut stopped = false;
    walk(source, Framing::of(ts), from, u64::MAX, |p, at| {
        let Some(lane) = lanes.iter_mut().find(|l| l.pid == p.pid) else {
            return Ok(ControlFlow::Continue(()));
        };
        if p.scrambled || lane.done {
            return Ok(ControlFlow::Continue(()));
        }
        let flow = if p.unit_start && at >= bytes.end {
            // Past the stretch: the open packet is complete, and nothing more starts.
            lane.done = true;
            lane.finish(&mut each)?
        } else {
            lane.packet(&p, at, limits, &mut each)?
        };
        stopped = flow.is_break() || lanes.iter().all(|l| l.done);
        Ok(if stopped {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        })
    })?;
    if stopped {
        return Ok(());
    }
    // The last packets.
    for lane in &mut lanes {
        if lane.finish(&mut each)?.is_break() {
            break;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
