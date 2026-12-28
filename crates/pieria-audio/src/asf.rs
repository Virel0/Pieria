//! An audio stream of an ASF file, its frames decoded in file order, each with the time the file
//! gives it in whole milliseconds. Decoding starts at the stream's start whatever the time asked
//! for, as the file's index is for its video.

use std::ops::ControlFlow;

use pieria_asf::{Format, each_frame};
use pieria_core::{Error, Limits, Source};
use pieria_probe::Codec;

use crate::frames::{Place, Tally};
use crate::sink::{Each, Sink, Time, Trim};
use crate::unsupported;
use crate::window::Seek;

/// The clock ASF's times count, in ticks a second.
const CLOCK: u64 = 1000;

/// Decodes the stream numbered `id` of the ASF file in `source`, whose codec is `codec`, and says
/// how many samples per channel it handed out. The first block is placed by its time, and later
/// ones by counting, their own times told beside it.
pub(crate) fn decode<S: Source + ?Sized>(
    source: &S,
    id: u64,
    codec: &Codec,
    limits: &Limits,
    seek: &Seek<'_>,
    each: &mut Each<'_>,
) -> Result<u64, Error> {
    let asf = pieria_asf::read(source, limits)?;
    let place = asf.streams.iter().position(|s| u64::from(s.number) == id);
    let place = place.ok_or(unsupported("a stream the file doesn't have"))?;
    let Some(Format::Audio(wave)) = asf.streams.get(place).map(|s| &s.format) else {
        return Err(unsupported("a stream that isn't audio"));
    };
    let mut frames = None;
    let mut first = None;
    let mut sink = Sink::new(each, Trim::default());
    seek.tell(&mut sink);
    let mut tally = Tally::default();
    each_frame(source, &asf, &[place], 0, limits, |f| {
        if frames.is_none() {
            let adts = || Ok(pieria_headers::aac::parse_adts(&f.data).is_ok());
            frames = Some(crate::avi::decoder(wave, codec, limits, adts)?);
        }
        let Some(frames) = &mut frames else {
            return Ok(ControlFlow::Break(()));
        };
        let start = *first.get_or_insert_with(|| {
            sink.place_at_time(f.time, CLOCK);
            f.time
        });
        sink.time(Some(Time {
            seconds: f.time.saturating_sub(start) as f64 / CLOCK as f64,
            within: 1.0 / CLOCK as f64,
            // PCM's frames are as long as its writer chose, the last one shorter.
            fixed: *codec != Codec::Pcm,
        }));
        if let Ok(ms) = u64::try_from(f.time) {
            frames.place(Place::Time(ms.saturating_mul(1_000_000)));
        }
        let flow = frames.packet(&f.data, &mut sink, &mut tally);
        pieria_core::buffers::give(f.data);
        flow
    })?;
    tally.verdict()?;
    Ok(sink.samples)
}
