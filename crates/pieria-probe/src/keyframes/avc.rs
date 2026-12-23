//! Cues in Matroska can point to non-IDR I pictures. Keep their original
//! times in the ordinary index and offer hosts a narrower set of cuts.

use super::*;
use pieria_headers::config::parse_avc_config;

fn unsupported() -> Error {
    Error::Unsupported {
        at: 0,
        what: "a missing or unsupported AVC random access index",
    }
}

/// Identify candidate IDR entry points for an indexed Matroska AVC
/// track. Read at most 24 MiB of prefixes, up to 3,000 cues. Reject an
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
    if report.container != Container::Matroska
        || s.codec != Codec::H264
        || video.parameter_sets_in_stream_only
    {
        return Err(unsupported());
    }
    let mkv = pieria_mkv::read(source, limits)?;
    let track = mkv
        .tracks
        .iter()
        .find(|t| t.number == s.id)
        .ok_or_else(unsupported)?;
    let config = parse_avc_config(&track.codec_private)?;
    let cues = pieria_mkv::read_cues(source, &mkv, limits)?;
    let selected = || cues.iter().filter(|cue| cue.track == s.id);
    if !(1..=3000).contains(&selected().count()) {
        return Err(unsupported());
    }
    let mut keyframes = Vec::new();
    let mut budget = 24 * 1024 * 1024;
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
    Ok(KeyframeList {
        schema: SCHEMA,
        stream,
        start_ns: report.start_ns,
        frame_rate: video.frame_rate,
        reorder_frames: video.reorder_frames,
        keyframes,
    })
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
