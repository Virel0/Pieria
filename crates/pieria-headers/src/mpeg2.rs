//! MPEG-1 and MPEG-2 video's sequence header and the extensions after it, and whether its first
//! picture is progressive. ITU-T H.262, which defines them, is available only behind an ITU account,
//! so the fields were learned by observation: `docs/observations/mpeg2-video.md` says how each
//! was confirmed, and `docs/observations/mpeg1.md` how MPEG-1's differ. Codes not observed give nothing rather than a guess.

use pieria_bits::BitReader;
use pieria_core::Error;

use crate::invalid;

/// What an MPEG-1 or MPEG-2 video stream's sequence header and extensions say.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Mpeg2Sequence {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// Whether this is MPEG-1 video, whose sequence header has no extension right after it as
    /// MPEG-2's does; None where the data ends before that's told.
    pub mpeg1: Option<bool>,
    /// The aspect code as written: 1 square pixels, 2 a 4:3 picture, 3 16:9, 4 2.21:1; in MPEG-1
    /// a pixel's shape instead.
    pub aspect_code: u8,
    /// Frames per second as a fraction, for the rate codes observed.
    pub frame_rate: Option<(u32, u32)>,
    /// The sequence extension's profile and level byte, if it has one.
    pub profile_and_level: Option<u8>,
    /// Whether the sequence extension says every frame is progressive.
    pub progressive_sequence: Option<bool>,
    /// The chroma format: 1 4:2:0, 2 4:2:2.
    pub chroma_format: Option<u8>,
    /// The display extension's colour primaries, transfer and matrix, as ITU-T H.273 code
    /// points, if it describes them.
    pub colour: Option<(u8, u8, u8)>,
    /// Whether the first picture's coding extension says it's a progressive frame.
    pub progressive_frame: Option<bool>,
    /// The sequence extension's low delay flag: clear when B-pictures may come.
    pub low_delay: Option<bool>,
}

impl Mpeg2Sequence {
    /// The shape of a pixel, from the aspect code and the size.
    pub fn sample_aspect_ratio(&self) -> Option<(u32, u32)> {
        if self.mpeg1 == Some(true) {
            let index = usize::from(self.aspect_code).checked_sub(1)?;
            return MPEG1_ASPECTS.get(index).copied();
        }
        let (w, h) = (u64::from(self.width), u64::from(self.height));
        let (num, den) = match self.aspect_code {
            1 => return Some((1, 1)),
            2 => (4 * h, 3 * w),
            3 => (16 * h, 9 * w),
            4 => (221 * h, 100 * w),
            _ => return None,
        };
        let g = gcd(num, den).max(1);
        Some((u32::try_from(num / g).ok()?, u32::try_from(den / g).ok()?))
    }

    /// Whether the video is interlaced: never in MPEG-1, not when the sequence is progressive, yes when neither
    /// it nor its first picture is, and unknown otherwise.
    pub fn interlaced(&self) -> Option<bool> {
        if self.mpeg1 == Some(true) {
            return Some(false);
        }
        match (self.progressive_sequence?, self.progressive_frame) {
            (true, _) => Some(false),
            (false, Some(false)) => Some(true),
            (false, _) => None,
        }
    }
}

fn gcd(mut a: u64, mut b: u64) -> u64 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}

/// The frame rates of codes 1 to 8, each seen in a file at that rate.
const FRAME_RATES: [(u32, u32); 8] = [
    (24_000, 1001),
    (24, 1),
    (25, 1),
    (30_000, 1001),
    (30, 1),
    (50, 1),
    (60_000, 1001),
    (60, 1),
];

/// MPEG-1's pixel shapes for aspect codes 1 to 14, as ffprobe gives them
/// (`docs/observations/mpeg1.md`).
const MPEG1_ASPECTS: [(u32, u32); 14] = [
    (1, 1),
    (49, 33),
    (64, 45),
    (239, 182),
    (36, 29),
    (32, 27),
    (169, 151),
    (178, 163),
    (54, 53),
    (196, 201),
    (187, 200),
    (200, 219),
    (127, 147),
    (134, 161),
];

const SEQUENCE_HEADER: u8 = 0xB3;
const EXTENSION: u8 = 0xB5;
const PICTURE: u8 = 0x00;

/// The start codes in `data` (`00 00 01` and a code byte), with where each one's data starts.
fn start_codes(data: &[u8]) -> impl Iterator<Item = (u8, usize)> + '_ {
    data.windows(4).enumerate().filter_map(|(i, w)| match w {
        [0, 0, 1, code] => Some((*code, i + 4)),
        _ => None,
    })
}

/// Finds the first sequence header in `data`, with the extensions after it and the first
/// picture's coding extension, if they're there. None if there's no sequence header.
pub fn find_sequence(data: &[u8]) -> Result<Option<Mpeg2Sequence>, Error> {
    let mut codes = start_codes(data).skip_while(|&(code, _)| code != SEQUENCE_HEADER);
    let Some((_, at)) = codes.next() else {
        return Ok(None);
    };
    let mut s = sequence_header(data.get(at..).unwrap_or_default())?;
    let mut after_picture = false;
    // ITU-T H.262 (6.2.2) puts exactly one sequence extension after a sequence header; only the
    // first counts, so a repeated one can't scale the frame rate again.
    let mut extended = false;
    for (code, at) in codes {
        s.mpeg1.get_or_insert(code != EXTENSION);
        let body = data.get(at..).unwrap_or_default();
        match code {
            PICTURE => after_picture = true,
            EXTENSION => {
                let mut r = BitReader::new(body);
                match (r.read_bits(4)?, after_picture) {
                    (1, false) if !extended => {
                        extended = true;
                        sequence_extension(&mut r, &mut s)?;
                    }
                    (2, false) => s.colour = display_extension(&mut r)?,
                    (8, true) => {
                        s.progressive_frame = Some(progressive_frame(&mut r)?);
                        break;
                    }
                    _ => {}
                }
            }
            SEQUENCE_HEADER => break,
            _ => {}
        }
    }
    Ok(Some(s))
}

fn sequence_header(body: &[u8]) -> Result<Mpeg2Sequence, Error> {
    let mut r = BitReader::new(body);
    let width = u32::try_from(r.read_bits(12)?).unwrap_or(0);
    let height = u32::try_from(r.read_bits(12)?).unwrap_or(0);
    if width == 0 || height == 0 {
        return Err(invalid("an MPEG-2 sequence header with no size"));
    }
    let aspect_code = u8::try_from(r.read_bits(4)?).unwrap_or(0);
    let rate_code = r.read_bits(4)?;
    let frame_rate = usize::try_from(rate_code)
        .ok()
        .and_then(|c| c.checked_sub(1))
        .and_then(|i| FRAME_RATES.get(i).copied());
    Ok(Mpeg2Sequence {
        width,
        height,
        mpeg1: None,
        aspect_code,
        frame_rate,
        profile_and_level: None,
        progressive_sequence: None,
        chroma_format: None,
        colour: None,
        progressive_frame: None,
        low_delay: None,
    })
}

/// The sequence extension: profile and level, progressive, chroma, and the frame rate's
/// numerator and denominator extensions. Size extensions other than 0 weren't observed.
fn sequence_extension(r: &mut BitReader<'_>, s: &mut Mpeg2Sequence) -> Result<(), Error> {
    s.profile_and_level = u8::try_from(r.read_bits(8)?).ok();
    s.progressive_sequence = Some(r.read_bit()?);
    s.chroma_format =
        Some(u8::try_from(r.read_bits(2)?).unwrap_or(0)).filter(|c| (1..=2).contains(c));
    if r.read_bits(4)? != 0 {
        return Err(Error::Unsupported {
            at: 0,
            what: "an MPEG-2 size of 4096 or more, as no file observed had",
        });
    }
    r.skip_bits(12 + 1 + 8)?; // bit rate and buffer extensions, a marker
    s.low_delay = Some(r.read_bit()?);
    let n = u32::try_from(r.read_bits(2)?).unwrap_or(0) + 1;
    let d = u32::try_from(r.read_bits(5)?).unwrap_or(0) + 1;
    s.frame_rate = s.frame_rate.map(|(num, den)| (num * n, den * d));
    Ok(())
}

/// The sequence display extension's colour description, if it has one.
fn display_extension(r: &mut BitReader<'_>) -> Result<Option<(u8, u8, u8)>, Error> {
    r.skip_bits(3)?; // video format
    if !r.read_bit()? {
        return Ok(None);
    }
    let mut code =
        || u8::try_from(r.read_bits(8)?).map_err(|_| invalid("a code wider than a byte"));
    Ok(Some((code()?, code()?, code()?)))
}

/// A picture coding extension's progressive frame flag.
fn progressive_frame(r: &mut BitReader<'_>) -> Result<bool, Error> {
    // f codes (16), intra DC precision (2), picture structure (2), top field first,
    // frame-predicted frame DCT, concealment vectors, quantiser scale type, intra VLC format,
    // alternate scan, repeat first field, chroma 4:2:0 type.
    r.skip_bits(16 + 2 + 2 + 8)?;
    r.read_bit()
}

/// Whether `start` holds an I-picture's header: after the picture start code, 10 bits of
/// temporal reference, then the coding type, 1 in every picture ffprobe marked as a keyframe
/// and 2 in the others (`docs/observations/mpeg2-video.md`).
pub fn starts_keyframe(start: &[u8]) -> bool {
    coding_type(start) == Some(1)
}

/// Whether the first picture in `start` is a B-picture, shown before the picture decoded just
/// before it: its coding type is 3.
pub fn starts_b_picture(start: &[u8]) -> bool {
    coding_type(start) == Some(3)
}

/// The first picture's coding type in `start`.
fn coding_type(start: &[u8]) -> Option<u8> {
    start_codes(start)
        .find(|&(code, _)| code == PICTURE)
        .and_then(|(_, at)| start.get(at + 1))
        .map(|b| (b >> 3) & 7)
}

/// The profile's name, for the profile and level bytes observed.
pub fn profile_name(profile_and_level: u8) -> Option<&'static str> {
    if profile_and_level == 0x85 {
        return Some("4:2:2");
    }
    if profile_and_level & 0x80 != 0 {
        return None;
    }
    match (profile_and_level >> 4) & 7 {
        1 => Some("High"),
        4 => Some("Main"),
        5 => Some("Simple"),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
