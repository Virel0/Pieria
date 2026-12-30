//! Audio files whose headers say how much there is.

use pieria_core::{Error, Limits, Source};

use super::framed::{after, units};
use super::{Found, chunks, ns};
use crate::frames::Units;
use crate::part::read;
use crate::report::Depth;
use crate::signature::{be32, le32};
use crate::stray::Stray;

/// How much of a FLAC file's end is looked through for its last frame.
const TAIL: u64 = 1024 * 1024;

/// WAV and AIFF: the size the file's first chunk gives, which is all of it.
pub(super) fn riff<S: Source + ?Sized>(
    source: &S,
    limits: &Limits,
    stray: &mut Stray<'_, S>,
) -> Result<Found, Error> {
    let head = read(source, 0, 28)?;
    let size = match head.first_chunk::<4>() {
        Some(b"FORM") => be32(&head, 4).map(u64::from),
        Some(b"RIFF") => le32(&head, 4).map(u64::from),
        // The real size of a file past 4 GiB is in the chunk after the type, `ds64`.
        _ => head
            .get(20..)
            .and_then(|b| b.first_chunk())
            .map(|b| u64::from_le_bytes(*b)),
    };
    // A writer that couldn't go back to fill it in left one of these.
    let size = size.filter(|s| !matches!(*s, 0 | 0xFFFF_FFFF | u64::MAX));
    let expected = size.map(|s| s.saturating_add(8));
    chunks::audio(source, head.starts_with(b"FORM"), expected, limits, stray)?;
    Ok(Found {
        cut_short: expected.map(|e| source.size().is_some_and(|s| s < e)),
        expected_size: expected,
        ..Found::default()
    })
}

/// FLAC: its header's count of samples against the last frame's place in the stream.
pub(super) fn flac<S: Source + ?Sized>(
    source: &S,
    limits: &Limits,
    stray: &mut Stray<'_, S>,
) -> Result<Found, Error> {
    let file = pieria_flac::read(source, limits)?;
    for block in file.metadata.iter().filter(|b| b.kind == FLAC_PADDING) {
        stray.padding(block.at, block.at.saturating_add(block.len.into()))?;
    }
    let size = source.size().unwrap_or(0);
    if file.audio_at > size {
        // The last block of its header runs past the end.
        return Ok(Found {
            cut_short: Some(true),
            ..Found::default()
        });
    }
    let find = |to: u64| -> Result<_, Error> {
        let from = to.saturating_sub(TAIL).max(file.audio_at);
        let data = read(source, from, usize::try_from(to - from).unwrap_or(0))?;
        let last = pieria_flac::last_frame(&data, &file.info, limits);
        Ok(last.map(|l| (l.samples, from.saturating_add(l.end as u64))))
    };
    let mut last = find(size)?;
    if last.is_none() {
        // The frames stop further back: halve to where, by pieces that overlap.
        let step = TAIL / 2;
        let (mut low, mut high) = (0u64, size.saturating_sub(file.audio_at).div_ceil(step));
        while low.saturating_add(1) < high {
            let middle = low.midpoint(high);
            let to = file.audio_at.saturating_add(middle * step);
            match find(to.min(size))? {
                Some(found) => (low, last) = (middle, Some(found)),
                None => high = middle,
            }
        }
        if let Some((_, end)) = last {
            last = find(end.saturating_add(step).min(size))?.or(last);
        }
    }
    after(source, last.map_or(file.audio_at, |l| l.1), stray)?;
    Ok(counted(
        file.info.total_samples,
        last.map(|l| l.0),
        u64::from(file.info.sample_rate),
    ))
}

/// FLAC's block type for padding (RFC 9639, 8.1).
const FLAC_PADDING: u8 = 1;

/// WavPack: the count of samples each block repeats, against where the last block ends.
pub(super) fn wavpack<S: Source + ?Sized>(
    source: &S,
    depth: Depth,
    stray: &mut Stray<'_, S>,
) -> Result<Found, Error> {
    let walked = units(source, Units::WavPack, 0, depth, stray)?;
    let Some(at) = walked.last else {
        return Ok(Found::default());
    };
    let Ok(block) = pieria_wavpack::Header::parse(&read(source, at, pieria_wavpack::HEADER)?)
    else {
        return Ok(Found::default());
    };
    let held = block.block_index.saturating_add(u64::from(block.samples));
    let rate = u64::from(block.sample_rate().unwrap_or(0));
    let mut found = counted(block.total_samples, Some(held), rate);
    found.cut_short = walked.cut.or(found.cut_short);
    Ok(found)
}

/// Monkey's Audio: where its header says the frames end, from version 3.98 on.
pub(super) fn ape<S: Source + ?Sized>(
    source: &S,
    limits: &Limits,
    stray: &mut Stray<'_, S>,
) -> Result<Found, Error> {
    let file = pieria_ape::read(source, limits)?;
    let Some(end) = file.end else {
        return Ok(Found::default());
    };
    let cut = source.size().map(|size| size < end);
    if cut == Some(false) {
        after(source, end, stray)?;
    }
    let total = ns(file.info.samples(), file.info.sample_rate.into());
    Ok(Found {
        cut_short: cut,
        duration_ns: total,
        ends: total
            .filter(|_| cut == Some(false))
            .map(|end| (0, end))
            .into_iter()
            .collect(),
        ..Found::default()
    })
}

/// Musepack: where its packets end, or in stream version 7 its frames, each of which has to be
/// stepped through.
pub(super) fn musepack<S: Source + ?Sized>(
    source: &S,
    depth: Depth,
    limits: &Limits,
    stray: &mut Stray<'_, S>,
) -> Result<Found, Error> {
    let file = pieria_mpc::read(source, limits)?;
    let total = file.info.samples;
    let duration_ns = total.and_then(|n| ns(n, file.info.sample_rate.into()));
    let packets = file.info.version > 7;
    let end = if packets || depth == Depth::Everything {
        pieria_mpc::end(source, &file)
    } else {
        return Ok(Found {
            duration_ns,
            ..Found::default()
        });
    };
    let cut = end.as_ref().ok().map(Option::is_none);
    if let (Ok(Some(end)), true) = (end, packets) {
        // Version 7 may have a frame more than it counts, for the filter bank's delay.
        after(source, end, stray)?;
    }
    Ok(Found {
        cut_short: cut,
        duration_ns,
        ends: duration_ns
            .filter(|_| cut == Some(false))
            .map(|end| (0, end))
            .into_iter()
            .collect(),
        ..Found::default()
    })
}

/// MPEG audio: the count of frames in its first one, where its encoder left it, against the
/// frames there are, where all were stepped through.
pub(super) fn mpeg<S: Source + ?Sized>(
    source: &S,
    depth: Depth,
    stray: &mut Stray<'_, S>,
) -> Result<Found, Error> {
    let start = pieria_probe::id3_end(&read(source, 0, 10)?).unwrap_or(0);
    let walked = units(source, Units::Mpeg, start, depth, stray)?;
    let head = read(source, start, 8 * 1024)?;
    let header = pieria_mp3::Header::parse(&head).ok();
    let frames = pieria_mp3::Info::parse(&head).and_then(|i| i.frames);
    let (Some(header), Some(frames)) = (header, frames) else {
        return Ok(Found {
            cut_short: walked.cut,
            ..Found::default()
        });
    };
    // The frame that holds the count isn't in it.
    let held = walked.count.map(|n| n.saturating_sub(1));
    let time = |frames: u64| {
        let samples = frames.saturating_mul(header.samples() as u64);
        ns(samples, header.sample_rate().into())
    };
    Ok(Found {
        cut_short: walked.cut.or(held.map(|n| n < u64::from(frames))),
        duration_ns: time(frames.into()),
        ends: held
            .and_then(time)
            .map(|end| (0, end))
            .into_iter()
            .collect(),
        ..Found::default()
    })
}

/// What a count of samples in the header, and the samples held, say.
fn counted(total: Option<u64>, held: Option<u64>, rate: u64) -> Found {
    Found {
        cut_short: total.zip(held).map(|(total, held)| held < total),
        duration_ns: total.and_then(|n| ns(n, rate)),
        ends: held
            .and_then(|n| ns(n, rate))
            .map(|end| (0, end))
            .into_iter()
            .collect(),
        ..Found::default()
    }
}
