//! Audio files whose headers say how much there is.

use pieria_core::{Error, Limits, Source};

use super::{Found, TAIL, last, ns};
use crate::frames::{Step, Units, walk};
use crate::part::read;
use crate::report::Depth;
use crate::signature::{be32, le32};

/// WAV and AIFF: the size the file's first chunk gives, which is all of it.
pub(super) fn riff<S: Source + ?Sized>(source: &S) -> Result<Found, Error> {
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
    Ok(Found {
        cut_short: expected.map(|e| source.size().is_some_and(|s| s < e)),
        expected_size: expected,
        ..Found::default()
    })
}

/// FLAC: its header's count of samples against the last frame's place in the stream.
pub(super) fn flac<S: Source + ?Sized>(source: &S, limits: &Limits) -> Result<Found, Error> {
    let file = pieria_flac::read(source, limits)?;
    let size = source.size().unwrap_or(0);
    let from = size.saturating_sub(TAIL).max(file.audio_at);
    let tail = read(source, from, usize::try_from(TAIL).unwrap_or(0))?;
    let held = pieria_flac::last_frame(&tail, &file.info, limits).map(|l| l.samples);
    Ok(counted(
        file.info.total_samples,
        held,
        u64::from(file.info.sample_rate),
    ))
}

/// WavPack: the count of samples each block repeats, against where the last block ends.
pub(super) fn wavpack<S: Source + ?Sized>(source: &S) -> Result<Found, Error> {
    let (Some(at), cut) = last(source, Units::WavPack)? else {
        return Ok(Found::default());
    };
    let Ok(block) = pieria_wavpack::Header::parse(&read(source, at, pieria_wavpack::HEADER)?)
    else {
        return Ok(Found::default());
    };
    let held = block.block_index.saturating_add(u64::from(block.samples));
    let rate = u64::from(block.sample_rate().unwrap_or(0));
    let mut found = counted(block.total_samples, Some(held), rate);
    found.cut_short = cut.or(found.cut_short);
    Ok(found)
}

/// MPEG audio: the count of frames in its first one, where its encoder left it, against the
/// frames there are, counted only where the whole file is to be read.
pub(super) fn mpeg<S: Source + ?Sized>(source: &S, depth: Depth) -> Result<Found, Error> {
    let start = pieria_probe::id3_end(&read(source, 0, 10)?).unwrap_or(0);
    let head = read(source, start, 8 * 1024)?;
    let cut_short = last(source, Units::Mpeg)?.1;
    let header = pieria_mp3::Header::parse(&head).ok();
    let frames = pieria_mp3::Info::parse(&head).and_then(|i| i.frames);
    let (Some(header), Some(frames)) = (header, frames) else {
        return Ok(Found {
            cut_short,
            ..Found::default()
        });
    };
    let mut held = None;
    if depth == Depth::Everything {
        // The frame that holds the count isn't in it.
        let mut n = 0u64;
        walk(source, Units::Mpeg, start, |step| {
            n = n.saturating_add(u64::from(matches!(step, Step::Unit { .. })));
        })?;
        held = Some(n.saturating_sub(1));
    }
    let samples = |frames: u64| {
        ns(
            frames.saturating_mul(header.samples() as u64),
            header.sample_rate().into(),
        )
    };
    Ok(Found {
        cut_short: cut_short.or(held.map(|n| n < u64::from(frames))),
        duration_ns: samples(frames.into()),
        ends: held
            .and_then(samples)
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
