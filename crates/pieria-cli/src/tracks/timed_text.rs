//! Only accept edits that show the complete timed text track once, at normal speed.
//! A leading empty edit is in movie ticks. The samples are in media ticks.
use pieria_core::Error;
use pieria_mp4::{Movie, Track, TrackSample};

const UNSUPPORTED: Error = Error::Unsupported {
    at: 0,
    what: "MP4 timed text on the movie timeline",
};

pub(super) fn delay(movie: &Movie, track: &Track) -> Result<i64, Error> {
    if movie.fragmented
        || movie.timescale == 0
        || track.timescale == 0
        || track.media_duration == 0
        || track.entries.len() != 1
        || movie.tracks.iter().filter(|t| t.id == track.id).count() != 1
        || track.edits.iter().any(|e| e.rate != 0x10000)
    {
        return Err(UNSUPPORTED);
    }
    let (gap, play) = match track.edits.as_slice() {
        [] => return Ok(0),
        [play] => (0, play),
        [gap, play] if gap.media_time.is_none() => (gap.duration, play),
        _ => return Err(UNSUPPORTED),
    };
    if play.media_time != Some(0)
        || u128::from(play.duration) * u128::from(track.timescale)
            < u128::from(track.media_duration) * u128::from(movie.timescale)
    {
        return Err(UNSUPPORTED);
    }
    i64::try_from(u128::from(gap) * 1_000_000_000 / u128::from(movie.timescale))
        .map_err(|_| UNSUPPORTED)
}

// A single styl box can switch only the three faces WebVTT carries.
// Keep the run count small since the renderer checks them per character.
fn emphasis(description: &[u8], text: &str, modifiers: &[u8]) -> Result<(), Error> {
    let (&size, rest) = modifiers.split_first_chunk::<4>().ok_or(UNSUPPORTED)?;
    let (&count, bytes) = rest
        .strip_prefix(b"styl")
        .and_then(|body| body.split_first_chunk::<2>())
        .ok_or(UNSUPPORTED)?;
    let (runs, trailing) = bytes.as_chunks::<12>();
    if usize::try_from(u32::from_be_bytes(size)).ok() != Some(modifiers.len())
        || !(1..=16).contains(&runs.len())
        || usize::from(u16::from_be_bytes(count)) != runs.len()
        || !trailing.is_empty()
    {
        return Err(UNSUPPORTED);
    }
    // Start and end offsets count characters. Decline ambiguous offsets
    // where Unicode scalar and UTF-16 code unit counts differ.
    let length = text.chars().count();
    if length != text.encode_utf16().count() {
        return Err(UNSUPPORTED);
    }
    // The default style in the sample description starts at byte 18.
    // Ignore its four character range bytes. Require a plain default face
    // and preserve the exact font ID, size and colour.
    let Some([font_hi, font_lo, 0, appearance @ ..]) = description.get(22..30) else {
        return Err(UNSUPPORTED);
    };
    let mut previous = 0;
    for [s0, s1, e0, e1, hi, lo, face, rest @ ..] in runs {
        let start = usize::from(u16::from_be_bytes([*s0, *s1]));
        let end = usize::from(u16::from_be_bytes([*e0, *e1]));
        if start < previous
            || start >= end
            || end > length
            || face & !7 != 0
            || (hi, lo) != (font_hi, font_lo)
            || rest != appearance
        {
            return Err(UNSUPPORTED);
        }
        previous = end;
    }
    Ok(())
}

/// Reject unsupported formatting and clock overflow before emitting any cue.
pub(super) fn shift(
    s: &TrackSample,
    track: &Track,
    description: &[u8],
    at: i64,
    delay: i64,
) -> Result<i64, Error> {
    let (&length, rest) = s.data.split_first_chunk::<2>().ok_or(UNSUPPORTED)?;
    let (bytes, modifiers) = rest
        .split_at_checked(usize::from(u16::from_be_bytes(length)))
        .ok_or(UNSUPPORTED)?;
    let text = std::str::from_utf8(bytes).map_err(|_| UNSUPPORTED)?;
    if !modifiers.is_empty() {
        emphasis(description, text, modifiers)?;
    }
    let end = u64::try_from(s.sample.presentation_time)
        .ok()
        .and_then(|n| n.checked_add(u64::from(s.duration)))
        .ok_or(UNSUPPORTED)?;
    if end > track.media_duration || bytes.contains(&0) || (!text.is_empty() && s.duration == 0) {
        return Err(UNSUPPORTED);
    }
    let end_ns = u128::from(end) * 1_000_000_000 / u128::from(track.timescale);
    i64::try_from(end_ns)
        .ok()
        .and_then(|ns| ns.checked_add(delay))
        .ok_or(UNSUPPORTED)?;
    at.checked_add(delay).ok_or(UNSUPPORTED)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn caps_runs_and_requires_unambiguous_positions() {
        let mut description = vec![0; 22];
        description.extend_from_slice(&[0, 1, 0, 16, 255, 255, 255, 255]);
        let styles = |count: u8| {
            let mut data = (10 + u32::from(count) * 12).to_be_bytes().to_vec();
            data.extend_from_slice(b"styl");
            data.extend_from_slice(&[0, count]);
            for i in 0..count {
                data.extend_from_slice(&[0, i, 0, i + 1, 0, 1, 2, 16, 255, 255, 255, 255]);
            }
            data
        };
        let text = "x".repeat(17);
        assert!(emphasis(&description, &text, &styles(16)).is_ok());
        assert!(emphasis(&description, &text, &styles(17)).is_err());
        assert!(emphasis(&description, &text, &styles(0)).is_err());
        assert!(emphasis(&description, "古今", &styles(2)).is_ok());
        assert!(emphasis(&description, "𐐀x", &styles(2)).is_err());
        assert!(emphasis(&[], &text, &styles(1)).is_err());
    }
}
