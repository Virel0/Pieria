//! The configuration record in MP4's `vpcC` box, which a VP9 sample description carries, laid out
//! as observed in ffmpeg's files (`docs/observations/vp9-in-mp4.md`).

use pieria_core::Error;

use super::UNSPECIFIED;
use crate::invalid;

/// What a `vpcC` box says of its stream, whose own frame headers say it too, but for the
/// primaries and transfer. Its level isn't kept: ffmpeg writes one that leaves the frame rate
/// out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VpConfig {
    /// The profile, 0 to 3.
    pub profile: u8,
    /// Bits per sample: 8, 10 or 12.
    pub bit_depth: u8,
    /// `subsampling_x` and `subsampling_y`, as [`super::ColorConfig`] has them; none for a chroma
    /// format not observed.
    pub subsampling: Option<[bool; 2]>,
    /// Whether samples use the full range.
    pub full_range: bool,
    /// The primaries, transfer and matrix in ITU-T H.273's code points.
    pub codes: [u8; 3],
}

impl VpConfig {
    /// The primaries, transfer and matrix, where any of them is specified.
    pub fn described(&self) -> Option<[u8; 3]> {
        (self.codes != [UNSPECIFIED; 3]).then_some(self.codes)
    }
}

/// Reads a `vpcC` box's body: its version, 1, and flags, then the profile, the level, a byte of
/// the bit depth (4 bits), chroma format (3) and range (1), and the three colour codes. What
/// follows them (setup data, which VP9 has none of) isn't read. Another version, or a profile
/// or bit depth VP9 doesn't have, is refused.
pub fn parse_vp_config(data: &[u8]) -> Result<VpConfig, Error> {
    let (head, _) = data
        .split_first_chunk::<10>()
        .ok_or(Error::Truncated { at: 0 })?;
    let [version, _, _, _, profile, _level, format, codes @ ..] = *head;
    if version != 1 {
        return Err(Error::Unsupported {
            at: 0,
            what: "a VP9 configuration record other than version 1",
        });
    }
    let bit_depth = format >> 4;
    if profile > 3 || !matches!(bit_depth, 8 | 10 | 12) {
        return Err(invalid("a VP9 configuration record's profile or bit depth"));
    }
    Ok(VpConfig {
        profile,
        bit_depth,
        subsampling: match (format >> 1) & 7 {
            // 4:2:0, by where its chroma samples lie.
            0 | 1 => Some([true, true]),
            2 => Some([true, false]),
            3 => Some([false, false]),
            _ => None,
        },
        full_range: format & 1 != 0,
        codes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_records_ffmpeg_writes() {
        // By ffmpeg 9.0.2 for each `-pix_fmt` and colour: profile, depth, chroma, range, codes.
        let (halved, across, full) = ([true, true], [true, false], [false, false]);
        for (record, profile, bit_depth, subsampling, full_range, codes) in [
            // yuv420p, narrow BT.709; the same at full range; unspecified, chroma sited left
            ([0, 10, 0x82, 1, 1, 1], 0, 8, halved, false, [1, 1, 1]),
            ([0, 10, 0x83, 1, 1, 1], 0, 8, halved, true, [1, 1, 1]),
            ([0, 10, 0x80, 2, 2, 2], 0, 8, halved, false, [2, 2, 2]),
            // yuv420p10le PQ and HLG, yuv420p12le PQ
            ([2, 10, 0xA2, 9, 16, 9], 2, 10, halved, false, [9, 16, 9]),
            ([2, 10, 0xA2, 9, 18, 9], 2, 10, halved, false, [9, 18, 9]),
            ([2, 10, 0xC2, 9, 16, 9], 2, 12, halved, false, [9, 16, 9]),
            // yuv422p10le, yuv444p, gbrp
            ([3, 10, 0xA4, 1, 1, 1], 3, 10, across, false, [1, 1, 1]),
            ([1, 10, 0x86, 1, 1, 1], 1, 8, full, false, [1, 1, 1]),
            ([1, 10, 0x87, 1, 13, 0], 1, 8, full, true, [1, 13, 0]),
        ] {
            let body = [&[1, 0, 0, 0], record.as_slice(), &[0, 0]].concat();
            let c = parse_vp_config(&body).unwrap();
            let want = VpConfig {
                profile,
                bit_depth,
                subsampling: Some(subsampling),
                full_range,
                codes,
            };
            assert_eq!(c, want, "{record:?}");
            assert_eq!(c.described(), (codes != [2, 2, 2]).then_some(codes));
        }
    }

    #[test]
    fn refuses_what_it_cannot_tell() {
        let good = [1, 0, 0, 0, 2, 10, 0xA2, 9, 16, 9, 0, 0];
        // Cut before its last colour code; ffmpeg writes an empty box for 4:4:0.
        for len in 0..10 {
            assert!(parse_vp_config(&good[..len]).is_err(), "{len}");
        }
        assert!(parse_vp_config(&good[..10]).is_ok());
        let with = |at: usize, value| {
            let mut body = good;
            body[at] = value;
            parse_vp_config(&body)
        };
        assert!(with(0, 0).is_err(), "version 0");
        assert!(with(4, 4).is_err(), "profile 4");
        assert!(with(6, 0x92).is_err(), "9 bits");
        assert_eq!(with(6, 0xA8).unwrap().subsampling, None, "chroma format 4");
    }
}
