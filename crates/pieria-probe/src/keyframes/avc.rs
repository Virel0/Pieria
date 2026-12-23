//! Cues in Matroska and sync samples in MP4 can point to non-IDR I pictures. Keep their original
//! times in the ordinary index and offer hosts a narrower set of cuts.

use super::*;
use pieria_headers::config::parse_avc_config;

const MAX_POINTS: usize = 3000;
const MAX_PREFIX_BYTES: u64 = 24 * 1024 * 1024;

fn unsupported() -> Error {
    Error::Unsupported {
        at: 0,
        what: "a missing or unsupported AVC random access index",
    }
}

/// Identify candidate IDR entry points for an indexed Matroska or MP4
/// AVC track. Read up to 24 MiB of prefixes across at most 3,000 candidates. Reject an
/// incomplete index or a leading open group. The muxer must still
/// validate whole pictures and parameter sets before emitting any cut.
pub fn avc_idrs<S: Source + ?Sized>(
    source: &S,
    limits: &Limits,
    stream: usize,
) -> Result<KeyframeList, Error> {
    let report = crate::probe(source, limits)?;
    let (_, s) = pick(&report, Some(stream))?;
    let Details::Video(video) = &s.details else {
        return Err(not_video());
    };
    if s.codec != Codec::H264 || video.parameter_sets_in_stream_only {
        return Err(unsupported());
    }
    let keyframes = match report.container {
        Container::Matroska => matroska_idrs(source, limits, s.id)?,
        Container::Mp4 => mp4_idrs(source, limits, s.id)?,
        _ => return Err(unsupported()),
    };
    Ok(KeyframeList {
        schema: SCHEMA,
        stream,
        start_ns: report.start_ns,
        frame_rate: video.frame_rate,
        reorder_frames: video.reorder_frames,
        keyframes,
    })
}

fn matroska_idrs<S: Source + ?Sized>(
    source: &S,
    limits: &Limits,
    id: u64,
) -> Result<Vec<Keyframe>, Error> {
    let mkv = pieria_mkv::read(source, limits)?;
    let track = mkv
        .tracks
        .iter()
        .find(|t| t.number == id)
        .ok_or_else(unsupported)?;
    let config = parse_avc_config(&track.codec_private)?;
    let cues = pieria_mkv::read_cues(source, &mkv, limits)?;
    let selected = || cues.iter().filter(|cue| cue.track == id);
    if !(1..=MAX_POINTS).contains(&selected().count()) {
        return Err(unsupported());
    }
    let mut keyframes = Vec::new();
    let mut budget = MAX_PREFIX_BYTES;
    let mut last = None;
    for cue in selected() {
        if last.is_some_and(|time| time >= cue.time) {
            return Err(unsupported());
        }
        let (prefix, length) =
            pieria_mkv::cue_prefix(source, &mkv, cue, track, limits, &mut budget)?;
        if idr(&prefix, length, usize::from(config.nal_length_size))? {
            let pts_ns = cue
                .time
                .checked_mul(mkv.info.timestamp_scale)
                .and_then(|t| i64::try_from(t).ok())
                .ok_or_else(unsupported)?;
            keyframes.push(Keyframe {
                pts_ns,
                dts_ns: None,
            });
        } else if last.is_none() {
            return Err(unsupported());
        }
        last = Some(cue.time);
    }
    Ok(keyframes)
}

/// The single, statically configured AVC track selected for a host cut.
/// Both the candidate index and direct fragment requests must refuse
/// ambiguous descriptions and edits the muxer cannot reproduce.
pub fn avc_mp4_track<'a>(movie: &'a Movie, id: u64, limits: &Limits) -> Result<&'a Track, Error> {
    let mut tracks = movie.tracks.iter().filter(|t| u64::from(t.id) == id);
    let track = tracks.next().ok_or_else(unsupported)?;
    let [entry] = track.entries.as_slice() else {
        return Err(unsupported());
    };
    let tables = &track.sample_tables;
    let sync = tables.sync_samples.as_deref().ok_or_else(unsupported)?;
    let count = tables.sizes.count();
    limits.elements(count, 0)?;
    // A simple edit can account for reorder delay. Do not copy through
    // a deliberate end trim. Allow rounding by one movie tick.
    let supported_edit = track.edits.iter().all(|edit| {
        edit.rate == 0x10000
            && edit.media_time.is_some()
            && (u128::from(edit.duration) + 1) * u128::from(track.timescale)
                >= u128::from(track.media_duration) * u128::from(movie.timescale)
    });
    if movie.fragmented
        || movie.major_brand.is_none_or(|brand| &brand.0 == b"qt  ")
        || id == 0
        || movie.timescale == 0
        || tracks.next().is_some()
        // Truncating a timestamp to nanoseconds must still round back
        // to the same track tick when the host requests the cut.
        || !(1..=500_000_000).contains(&track.timescale)
        || track.edits.len() > 1
        || !supported_edit
        || tables.chunks.iter().any(|run| run.description != 1)
        || sync.len() > MAX_POINTS
        || sync.first() != Some(&1)
        || !sync.is_sorted_by(|a, b| a < b)
        || sync.last().is_some_and(|&n| u64::from(n) > count)
        || entry.format.bytes() != *b"avc1"
        || entry.extra.iter().filter(|e| &e.kind.0 == b"avcC").count() != 1
        || entry.extra.iter().any(|e| {
            matches!(
                &e.kind.0,
                b"dvcC" | b"dvvC" | b"dvwC" | b"sinf" | b"hvcC" | b"mvcC" | b"svcC" | b"clap"
            )
        })
    {
        return Err(unsupported());
    }
    Ok(track)
}

fn mp4_idrs<S: Source + ?Sized>(
    source: &S,
    limits: &Limits,
    id: u64,
) -> Result<Vec<Keyframe>, Error> {
    let movie = pieria_mp4::read(source, limits)?;
    let track = avc_mp4_track(&movie, id, limits)?;
    let bytes = track
        .entries
        .first()
        .and_then(|e| e.atom(b"avcC"))
        .ok_or_else(unsupported)?;
    let width = usize::from(parse_avc_config(bytes)?.nal_length_size);
    let mut budget = MAX_PREFIX_BYTES;
    let mut last = None;
    let mut keyframes = Vec::new();
    for sample in pieria_mp4::keyframes(&track.sample_tables, limits)? {
        let pts_ns = on_movie(&movie, track, sample.presentation_time);
        if last.is_some_and(|time| time >= pts_ns) || pts_ns < 0 {
            return Err(unsupported());
        }
        let size = u64::from(sample.size);
        let end = sample.offset.checked_add(size).ok_or_else(unsupported)?;
        if source.size().is_some_and(|len| end > len) {
            return Err(unsupported());
        }
        let count = size.min(8192);
        budget = budget.checked_sub(count).ok_or_else(unsupported)?;
        let mut prefix = vec![0; limits.allocation(count, sample.offset)?];
        pieria_core::read_exact_at(source, sample.offset, &mut prefix)?;
        if idr(&prefix, size, width)? {
            let ticks = i64::try_from(sample.decode_time).map_err(|_| unsupported())?;
            keyframes.push(Keyframe {
                pts_ns,
                dts_ns: Some(on_movie(&movie, track, ticks)),
            });
        } else if last.is_none() {
            return Err(unsupported());
        }
        last = Some(pts_ns);
    }
    Ok(keyframes)
}

// Inspect the first coded slice. The prefix can end inside its payload.
fn idr(mut bytes: &[u8], mut remaining: u64, width: usize) -> Result<bool, Error> {
    if !(1..=4).contains(&width) {
        return Err(unsupported());
    }
    loop {
        let (count, unit) = bytes.split_at_checked(width).ok_or_else(unsupported)?;
        let size = count.iter().fold(0u32, |n, b| n << 8 | u32::from(*b));
        if size < 2 {
            return Err(unsupported());
        }
        remaining = remaining
            .checked_sub(width as u64 + u64::from(size))
            .ok_or_else(unsupported)?;
        let header = *unit.first().filter(|b| **b < 128).ok_or_else(unsupported)?;
        match header & 31 {
            5 if header & 0x60 != 0 => return Ok(true),
            1 => return Ok(false),
            6 | 7 | 8 | 9 | 12 => bytes = unit.get(size as usize..).ok_or_else(unsupported)?,
            _ => return Err(unsupported()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slice_prefix_distinguishes_a_reset_from_an_ordinary_i_picture() {
        // AUD, SPS, PPS and SEI before the first slice. Its body can
        // extend past the prefix but must fit the declared frame.
        let prefix = [2, 9, 1, 2, 7, 1, 2, 8, 1, 2, 6, 1, 20, 0x65];
        assert_eq!(idr(&prefix, 33, 1), Ok(true));
        assert!(idr(&prefix, 32, 1).is_err());
        assert_eq!(idr(&[0, 5, 0x61], 7, 2), Ok(false));
        assert_eq!(idr(&[0, 0, 0, 5, 0x65], 9, 4), Ok(true));
    }

    #[test]
    fn never_find_idrs_by_scanning_opaque_payloads() {
        for data in [
            &[2, 6, 0x65][..],
            &[3, 6, 2, 0x65],
            &[2, 0xe5],
            &[2, 5],
            &[2, 0x74],
            &[0, 2, 0x65],
        ] {
            assert!(idr(data, 40, 1).is_err());
        }
        assert_eq!(idr(&[2, 0x61, 0x65, 2, 0x65, 1], 6, 1), Ok(false));
        assert!(idr(&[0, 0, 0, 2, 0x65], 6, 0).is_err());
    }
}
