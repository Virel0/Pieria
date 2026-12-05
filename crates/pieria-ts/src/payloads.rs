//! The first PES packets of each stream, put together from their transport packets (ITU-T
//! H.222.0, 2.4.3.6): what a reader needs to see each stream's codec headers.

use std::collections::HashMap;
use std::ops::ControlFlow;

use pieria_core::{Error, Limits, Source};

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

#[cfg(test)]
mod tests;
