//! ALAC from MP4 and Matroska decoded on the job's threads: its frames are independent, so
//! `pieria_alac::decode_threaded` shares them out while a thread of its own reads the
//! container, and the calling thread sends the blocks on in order, as
//! [`Frames::packet`](crate::frames::Frames::packet) does one packet at a time.

use std::ops::ControlFlow;
use std::sync::mpsc;

use pieria_core::{Error, Limits, Threads};
use pieria_pcm::Audio;

use crate::frames::Tally;
use crate::sink::{Placed, Sink};
use crate::speakers;

/// What reads a track's ALAC packets: it hands each one's bytes over, with the samples to cut
/// from the end of what it decodes to and where the container puts it, if it says, and stops when
/// that says false.
pub(crate) type Read<'r> = dyn FnMut(Vec<u8>, u64, Option<Placed>) -> bool + 'r;

/// Decodes the ALAC packets `read` hands over, of the stream `config` describes, on `threads`
/// threads, sending each block to `sink` with its cut and place and counting frames in `tally`: the same
/// blocks, cuts, places and errors as decoding them one at a time. A packet with no bytes decodes to
/// nothing, as there.
pub(crate) fn decode(
    config: pieria_alac::Config,
    limits: &Limits,
    threads: Threads,
    sink: &mut Sink<'_, '_>,
    tally: &mut Tally,
    read: impl FnOnce(&mut Read<'_>) -> Result<(), Error> + Send,
) -> Result<(), Error> {
    let order = speakers::alac(&config);
    // Each frame's cut and place, sent before its bytes, so they are there when its result is.
    let (cuts, cut_of) = mpsc::channel::<(u64, Option<Placed>)>();
    let read = move |feed: &mut dyn FnMut(Vec<u8>) -> bool| {
        // A place given with no bytes holds for the frame after.
        let mut place = None;
        read(&mut |bytes, cut, placed| {
            place = placed.or(place);
            if bytes.is_empty() {
                return true;
            }
            cuts.send((cut, place.take())).is_ok() && feed(bytes)
        })
    };
    pieria_alac::decode_threaded(threads, config, *limits, read, |result| {
        let (cut, place) = cut_of.recv().unwrap_or_default();
        if let Some(placed) = place {
            sink.place(placed);
        }
        sink.cut_next(cut, None);
        let flow = match result {
            Ok(block) => {
                let flow = sink.send(&Audio::Int(block), &order)?;
                tally.decoded += 1;
                flow
            }
            Err(e @ Error::Unsupported { .. }) => return Err(e),
            Err(e) => {
                sink.broken(tally.failed(e)?);
                ControlFlow::Continue(())
            }
        };
        sink.cut_next(0, None);
        Ok(flow)
    })
}
