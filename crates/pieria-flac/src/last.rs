//! The last whole frame of a stretch of a file, found from its end: how much audio a file holds
//! without decoding all of it.

use pieria_core::Limits;
use pieria_headers::flac::StreamInfo;

use crate::file::{matches_stream, starts_frame};
use crate::frame::FrameDecoder;
use crate::header::parse_header;

/// How many places that read as a frame's header are decoded before giving up: one that isn't a
/// frame passes the header's 8-bit CRC now and then.
const TRIES: usize = 16;

/// A whole frame's place in the data looked at, and in the stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LastFrame {
    /// Where it starts in the data.
    pub at: usize,
    /// Where it ends in the data.
    pub end: usize,
    /// How many samples per channel the stream has up to its end, by its own number.
    pub samples: u64,
}

/// The last frame of the stream `info` describes that `data` holds whole, both its CRCs checked;
/// `None` where none of the last few that look like one is, within `limits`.
pub fn last_frame(data: &[u8], info: &StreamInfo, limits: &Limits) -> Option<LastFrame> {
    let mut decoder = FrameDecoder::new(Some(*info), *limits);
    let mut tries = 0;
    for at in (0..data.len()).rev() {
        let rest = data.get(at..).unwrap_or_default();
        if !starts_frame(rest) {
            continue;
        }
        let Ok(header) = parse_header(rest) else {
            continue;
        };
        if tries == TRIES {
            return None;
        }
        tries += 1;
        let Ok((block, len)) = decoder.decode(rest) else {
            continue;
        };
        if matches_stream(&block, info).is_err() {
            continue;
        }
        // A fixed block size counts frames, each of the stream's one size but the last.
        let first = if header.variable {
            header.number
        } else {
            let size = u64::from(info.max_block_size.max(1));
            header.number.saturating_mul(size)
        };
        return Some(LastFrame {
            at,
            end: at.saturating_add(len),
            samples: first.saturating_add(u64::from(header.block_size)),
        });
    }
    None
}

#[cfg(test)]
mod tests {
    use pieria_core::Limits;

    use super::last_frame;

    #[test]
    fn the_last_whole_frame_says_how_much_audio_there_is() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/files");
        let mut looked = 0;
        for entry in std::fs::read_dir(path).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_none_or(|e| e != "flac") {
                continue;
            }
            let data = std::fs::read(&path).unwrap();
            let limits = Limits::default();
            let info = crate::read(&data[..], &limits).unwrap().info;
            let Some(total) = info.total_samples else {
                continue;
            };
            let last = last_frame(&data, &info, &limits).unwrap();
            assert_eq!((last.samples, last.end), (total, data.len()), "{path:?}");
            // Cut inside its last frame, it holds the ones before; bytes after it change nothing.
            let cut = last_frame(&data[..data.len() - 1], &info, &limits);
            assert!(
                cut.is_none_or(|c| c.end == last.at && c.samples < total),
                "{path:?}"
            );
            let more = [&data[..], &[0xFF, 0xF8, 1, 2, 3, 4, 5, 6]].concat();
            assert_eq!(last_frame(&more, &info, &limits), Some(last), "{path:?}");
            looked += 1;
        }
        assert!(looked > 3, "{looked}");
    }
}
