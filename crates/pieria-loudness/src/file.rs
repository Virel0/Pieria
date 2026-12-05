//! Measuring an audio stream of a file: decoded by `pieria-audio`, each channel weighed by the
//! speaker it feeds.

use std::ops::ControlFlow;

use pieria_audio::Audio;
use pieria_core::{Error, Limits, Source, Threads};
use pieria_probe::speakers::{CHR, CS, LFE1, LFE2, LHR, LS, LSR, LSS, LTR, RHR, RS, RSR, RSS, RTR};

use crate::{Meter, Role};

/// Measures audio stream `stream` of the file in `source` (its place in `pieria_probe`'s
/// report, or the first audio stream; see `pieria_audio::each_block`), within `limits`. `None`
/// for a stream that holds no audio. A stream whose sample rate or channels change part way is
/// refused as unsupported, so a host can hand it to a tool that follows the change.
pub fn measure_file<S: Source + Sync + ?Sized>(
    source: &S,
    stream: Option<usize>,
    limits: &Limits,
) -> Result<Option<Meter>, Error> {
    measure(limits, |each| {
        pieria_audio::each_block(source, stream, limits, each)?;
        Ok(())
    })
}

/// [`measure_file`], decoding on a thread of its own while the calling thread measures, where
/// `threads` is more than one (`pieria_audio::each_block_threaded`): the same measurement.
pub fn measure_file_threaded<S: Source + Sync + ?Sized>(
    source: &S,
    stream: Option<usize>,
    limits: &Limits,
    threads: Threads,
) -> Result<Option<Meter>, Error> {
    measure(limits, |each| {
        pieria_audio::each_block_threaded(source, stream, limits, threads, each)?;
        Ok(())
    })
}

/// The function a decode calls with each block.
type Each<'a> = dyn FnMut(&Audio<'_>, &[u32]) -> Result<ControlFlow<()>, Error> + 'a;

/// Measures what `decode` hands its function, within `limits`.
fn measure(
    limits: &Limits,
    decode: impl FnOnce(&mut Each<'_>) -> Result<(), Error>,
) -> Result<Option<Meter>, Error> {
    // The meter, and the rate and speakers it was made for.
    let mut measuring: Option<(Meter, u32, Vec<u32>)> = None;
    decode(&mut |audio, speakers| {
        let rate = match audio {
            Audio::Int(block) => block.sample_rate,
            Audio::Float(block) => block.sample_rate,
        };
        let meter = match measuring.as_mut() {
            Some((meter, r, s)) if *r == rate && s.as_slice() == speakers => meter,
            Some(_) => {
                return Err(Error::Unsupported {
                    at: 0,
                    what: "a stream whose sample rate or channels change",
                });
            }
            None => {
                let meter = Meter::new(rate, &roles(speakers), limits)?;
                &mut measuring.insert((meter, rate, speakers.to_vec())).0
            }
        };
        match audio {
            Audio::Int(block) => meter.add(block)?,
            Audio::Float(block) => meter.add_float(block)?,
        }
        Ok(ControlFlow::Continue(()))
    })?;
    Ok(measuring.map(|(meter, _, _)| meter))
}

/// How each channel counts, by the speaker it feeds, as ffmpeg's filters weigh them
/// (`docs/observations/loudness-range.md` and `docs/observations/audio-decoding.md`): the LFE
/// channels not at all, back, side and top back channels at 1.41, every other at 1. Where no
/// channel's speaker is known, the channels count as ffmpeg's layout for their number.
pub fn roles(speakers: &[u32]) -> Vec<Role> {
    if speakers.iter().all(|&s| s == 0) {
        return unlabelled(speakers.len());
    }
    let surround = LS | RS | CS | LSR | RSR | LSS | RSS | LHR | CHR | RHR | LTR | RTR;
    speakers
        .iter()
        .map(|&s| match s {
            _ if s & (LFE1 | LFE2) != 0 => Role::Excluded,
            _ if s & surround != 0 => Role::Surround,
            _ => Role::Front,
        })
        .collect()
}

/// How ffmpeg weighs `channels` channels whose speakers a file doesn't give: as its default
/// layout for that many, observed to be mono, stereo, 2.1, 4.0, 5.0, 5.1, 6.1 and 7.1. Past
/// eight, every channel counts at 1.
fn unlabelled(channels: usize) -> Vec<Role> {
    use Role::{Excluded as Lfe, Front as F, Surround as S};
    let roles: &[Role] = match channels {
        1 => &[F],
        2 => &[F, F],
        3 => &[F, F, Lfe],
        4 => &[F, F, F, S],
        5 => &[F, F, F, S, S],
        6 => &[F, F, F, Lfe, S, S],
        7 => &[F, F, F, Lfe, S, S, S],
        8 => &[F, F, F, Lfe, S, S, S, S],
        _ => return vec![F; channels],
    };
    roles.to_vec()
}

#[cfg(test)]
mod tests;
