//! ALAC from MP4 and Matroska decoded on the job's threads: its frames are independent, so
//! `pieria_alac::decode_threaded` shares them out while a thread of its own reads the
//! container, and the calling thread sends the blocks on in order, as
//! [`Frames::packet`](crate::frames::Frames::packet) does one packet at a time.

use std::ops::ControlFlow;
use std::sync::mpsc;

use pieria_core::{Error, Limits, Threads};
use pieria_pcm::Audio;

use crate::frames::Tally;
use crate::sink::Sink;
use crate::speakers;

/// What reads a track's ALAC packets: it hands each one's bytes over, with the samples to cut
/// from the end of what it decodes to, and stops when that says false.
pub(crate) type Read<'r> = dyn FnMut(Vec<u8>, u64) -> bool + 'r;

/// Decodes the ALAC packets `read` hands over, of the stream `config` describes, on `threads`
/// threads, sending each block to `sink` with its cut and counting frames in `tally`: the same
/// blocks, cuts and errors as decoding them one at a time. A packet with no bytes decodes to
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
    // Each frame's cut, sent before its bytes, so it is there when the frame's result is.
    let (cuts, cut_of) = mpsc::channel::<u64>();
    let read = move |feed: &mut dyn FnMut(Vec<u8>) -> bool| {
        read(&mut |bytes, cut| {
            if bytes.is_empty() {
                return true;
            }
            cuts.send(cut).is_ok() && feed(bytes)
        })
    };
    pieria_alac::decode_threaded(threads, config, *limits, read, |result| {
        sink.cut_next(cut_of.recv().unwrap_or(0), None);
        let flow = match result {
            Ok(block) => {
                let flow = sink.send(&Audio::Int(block), &order)?;
                tally.decoded += 1;
                flow
            }
            Err(e @ Error::Unsupported { .. }) => return Err(e),
            Err(e) => {
                tally.failed(e)?;
                ControlFlow::Continue(())
            }
        };
        sink.cut_next(0, None);
        Ok(flow)
    })
}
