//! An audio stream of an MPEG transport stream, its PES packets decoded in file order: AC-3,
//! E-AC-3, DTS, AAC (ADTS) and MP3 as one run of frames, whatever packets they were cut into,
//! and Blu-ray LPCM a packet at a time.

use pieria_core::{Error, Limits, Source};
use pieria_pcm::tracks::BluRayDecoder;
use pieria_probe::Codec;

use crate::frames::{ByteStream, Frames, Tally};
use crate::sink::{Each, Sink, Trim};
use crate::unsupported;

/// Decodes the stream with packet ID `pid` of the transport stream in `source`, whose codec is
/// `codec`, and says how many samples per channel it handed out.
pub(crate) fn decode<S: Source + ?Sized>(
    source: &S,
    pid: u64,
    codec: &Codec,
    limits: &Limits,
    each: &mut Each<'_>,
) -> Result<u64, Error> {
    let ts = pieria_ts::read(source, limits)?;
    let pid = u16::try_from(pid).map_err(|_| Error::Invalid {
        at: 0,
        what: "a packet ID out of range",
    })?;
    let mut sink = Sink::new(each, Trim::default());
    let mut tally = Tally::default();
    let mut frames = match codec {
        Codec::Ac3 | Codec::Eac3 => Frames::ac3(),
        Codec::Dts => Frames::dts(),
        Codec::Aac => Frames::adts(),
        Codec::Mp3 | Codec::Mp2 | Codec::Mp1 => Frames::mp3(),
        Codec::Pcm => Frames::BluRay(BluRayDecoder::new(*limits), None),
        _ => return Err(unsupported("a codec Pieria doesn't decode")),
    };
    if matches!(frames, Frames::BluRay(..)) {
        pieria_ts::each_payload(source, &ts, pid, limits, |p| {
            frames.packet(&p.data, &mut sink, &mut tally)
        })?;
    } else {
        let mut stream = ByteStream::default();
        let mut stopped = false;
        pieria_ts::each_payload(source, &ts, pid, limits, |p| {
            stream.push(&p.data, limits)?;
            let flow = stream.drain(&mut frames, &mut sink, &mut tally, false)?;
            stopped = flow.is_break();
            Ok(flow)
        })?;
        if !stopped {
            let _ = stream.drain(&mut frames, &mut sink, &mut tally, true)?;
        }
    }
    tally.verdict()?;
    Ok(sink.samples)
}
