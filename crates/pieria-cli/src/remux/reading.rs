//! Reading a copy's packets: on the thread that writes them, or on one of its own.

use pieria_core::{Error, pipeline};
use pieria_remux::Packet;

use super::Copy;
use crate::{Failure, failure};

/// How many packets, and how many of their bytes, the reading thread hands over at a time: up to
/// a few seconds of a film's frames. Handing them over one at a time wakes a thread per packet,
/// which cost more than reading apart saved; `docs/benchmarks/2026-12-05-remux.md` has the
/// timings.
const BATCH_PACKETS: usize = 256;
const BATCH_BYTES: usize = 1 << 20;

/// Reads the packets and copies them on the calling thread.
pub(super) fn on_one_thread(
    mut copy: Copy<'_>,
    read: impl FnOnce(&mut dyn FnMut(Packet) -> bool) -> Result<(), Error>,
) -> Result<(), Failure> {
    let mut failed: Option<Failure> = None;
    read(
        &mut |packet| match copy.packet(packet, &mut pieria_core::buffers::give) {
            Ok(()) => true,
            Err(f) => {
                failed = Some(f);
                false
            }
        },
    )
    .map_err(failure)?;
    if let Some(f) = failed {
        return Err(f);
    }
    copy.finish(&mut pieria_core::buffers::give)
}

/// Reads the packets on a thread of its own while the calling thread copies them, so reading
/// and writing overlap; the frames' buffers go back to the reading thread for reuse.
pub(super) fn read_ahead(
    mut copy: Copy<'_>,
    read: impl FnOnce(&mut dyn FnMut(Packet) -> bool) -> Result<(), Error> + Send,
) -> Result<(), Failure> {
    let batch = pipeline::Batch {
        items: BATCH_PACKETS,
        bytes: BATCH_BYTES,
        weigh: |p: &Packet| p.data.len(),
    };
    pipeline::read_ahead(
        batch,
        |feed| read(&mut |packet| feed.send(packet)),
        |packets| {
            while let Some(packet) = packets.next() {
                copy.packet(packet.map_err(failure)?, &mut |b| packets.give(b))?;
            }
            copy.finish(&mut |b| packets.give(b))
        },
    )
    .map_err(failure)?
}
