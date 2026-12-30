//! The headers of a video object layer, which stay for the whole stream, and of each picture
//! (`docs/observations/mpeg4-part2.md`).

use pieria_core::Error;
use pieria_mpeg2::parts::Bits;

use crate::tables::{INTER_MATRIX, INTRA_MATRIX, SCAN};
use crate::warp;

/// How a picture is coded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PictureType {
    /// From itself alone.
    I,
    /// From the reference frame before it.
    P,
    /// From the reference frames before and after it.
    B,
    /// From the reference frame before it, which may be moved, turned or scaled as a whole.
    S,
}

/// What a stream's headers say of all its pictures.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sequence {
    /// The width shown, in luma samples.
    pub width: u32,
    /// The height shown.
    pub height: u32,
    /// A sample's width to its height, 0 to 0 where the stream doesn't say.
    pub sample_aspect: (u32, u32),
    /// How many ticks a second the pictures' times count.
    pub ticks: u32,
    /// How many ticks each picture lasts, where the stream promises one length.
    pub fixed_ticks: Option<u32>,
    /// Whether pictures may be interlaced.
    pub interlaced: bool,
    /// The stream's colour description: primaries, transfer and matrix, and whether samples use the
    /// full range.
    pub colour: Colour,
}

impl Sequence {
    /// The width coded: whole macroblocks.
    pub fn coded_width(&self) -> u32 {
        self.width.next_multiple_of(16)
    }

    /// The height coded.
    pub fn coded_height(&self) -> u32 {
        self.height.next_multiple_of(16)
    }
}

/// A stream's colour description, in the code points of ITU-T H.273, as the visual object header
/// gives it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Colour {
    /// `video_range`: whether samples use the full range, where the header says.
    pub full_range: Option<bool>,
    /// Colour primaries, transfer characteristics and matrix coefficients.
    pub description: Option<[u8; 3]>,
}

/// What pictures move as a whole with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Sprite {
    /// How many points' movements a picture gives.
    pub(crate) points: u32,
    /// The movements' precision: 0 for half a sample, to 3 for a sixteenth.
    pub(crate) accuracy: u32,
}

/// The layer header: [`Sequence`], and what decoding needs besides.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Layer {
    pub(crate) sequence: Sequence,
    /// How many bits a picture's time within its second takes.
    pub(crate) time_bits: u32,
    pub(crate) sprite: Option<Sprite>,
    /// The weights of intra and inter blocks, row by row, where coefficients are scaled with weights
    /// as MPEG-2's are rather than as H.263's.
    pub(crate) matrices: Option<[[u8; 64]; 2]>,
    /// Whether vectors are in quarter samples.
    pub(crate) quarter: bool,
    /// Whether pictures may be cut in packets.
    pub(crate) resync: bool,
    /// Whether a packet holds its macroblocks' types and vectors before their coefficients.
    pub(crate) partitioned: bool,
}

fn unsupported(at: u64, what: &'static str) -> Error {
    Error::Unsupported { at, what }
}

/// The visual object header's colour (start code 0xB5).
pub(crate) fn visual_object(body: &[u8]) -> Colour {
    let mut b = Bits::new(body);
    if b.bit() {
        b.skip(7);
    }
    let mut c = Colour::default();
    // Type 1 is video; then whether its signal is described.
    if b.read(4) == 1 && b.bit() {
        b.skip(3);
        c.full_range = Some(b.bit());
        if b.bit() {
            c.description = Some([b.read(8) as u8, b.read(8) as u8, b.read(8) as u8]);
        }
    }
    if b.overrun() { Colour::default() } else { c }
}

/// Sample shapes by their code; 15 has its width and height follow.
fn aspect(b: &mut Bits<'_>) -> (u32, u32) {
    match b.read(4) {
        1 => (1, 1),
        2 => (12, 11),
        3 => (10, 11),
        4 => (16, 11),
        5 => (40, 33),
        15 => (b.read(8), b.read(8)),
        _ => (0, 0),
    }
}

/// How many bits count up to `ticks`, one at least.
fn time_bits(ticks: u32) -> u32 {
    (32 - ticks.saturating_sub(1).leading_zeros()).max(1)
}

/// The layer header's version, and what comes first in it: up to whether pictures may be interlaced.
fn sequence(b: &mut Bits<'_>, at: u64, colour: Colour) -> Result<(u32, Sequence), Error> {
    b.skip(9);
    // Version 1 lacks the tools of the later ones, and their flags.
    let version = if b.bit() {
        let v = b.read(4);
        b.skip(3);
        v
    } else {
        1
    };
    let sample_aspect = aspect(b);
    if b.bit() {
        // The control parameters: 4:2:0, low delay, and the decoder's buffer.
        if b.read(2) != 1 {
            return Err(unsupported(at, "MPEG-4 Part 2 video other than 4:2:0"));
        }
        b.skip(1);
        if b.bit() {
            b.skip(32);
            b.skip(32);
            b.skip(15);
        }
    }
    if b.read(2) != 0 {
        return Err(unsupported(at, "MPEG-4 Part 2 video objects with a shape"));
    }
    b.skip(1);
    let ticks = b.read(16);
    b.skip(1);
    let fixed_ticks = b.bit().then(|| b.read(time_bits(ticks)));
    b.skip(1);
    let width = b.read(13);
    b.skip(1);
    let height = b.read(13);
    b.skip(1);
    if width == 0 || height == 0 || ticks == 0 {
        return Err(Error::Invalid {
            at,
            what: "an MPEG-4 Part 2 picture size or rate of 0",
        });
    }
    let sequence = Sequence {
        width,
        height,
        sample_aspect,
        ticks,
        fixed_ticks: fixed_ticks.filter(|t| *t > 0),
        interlaced: b.bit(),
        colour,
    };
    Ok((version, sequence))
}

/// The video object layer header (start codes 0x20 to 0x2F).
pub(crate) fn layer(body: &[u8], at: u64, colour: Colour) -> Result<Layer, Error> {
    let mut b = Bits::new(body);
    let (version, sequence) = sequence(&mut b, at, colour)?;
    if !b.bit() {
        return Err(unsupported(at, "overlapped motion in MPEG-4 Part 2 video"));
    }
    let sprite = match b.read(if version == 1 { 1 } else { 2 }) {
        0 => None,
        2 => {
            let s = Sprite {
                points: b.read(6),
                accuracy: b.read(2),
            };
            if s.points > 3 || b.bit() {
                return Err(unsupported(
                    at,
                    "this kind of global motion in MPEG-4 Part 2",
                ));
            }
            Some(s)
        }
        _ => return Err(unsupported(at, "MPEG-4 Part 2 static sprites")),
    };
    if b.bit() {
        return Err(unsupported(at, "MPEG-4 Part 2 video of other than 8 bits"));
    }
    let matrices = if b.bit() {
        let intra = matrix(&mut b, &INTRA_MATRIX);
        Some([intra, matrix(&mut b, &INTER_MATRIX)])
    } else {
        None
    };
    let quarter = version != 1 && b.bit();
    if !b.bit() {
        return Err(unsupported(at, "MPEG-4 Part 2 complexity estimation"));
    }
    let resync = !b.bit();
    let partitioned = b.bit();
    if partitioned && (b.bit() || sequence.interlaced) {
        let what = "reversible codes, or interlaced pictures in parts, in MPEG-4 Part 2 video";
        return Err(unsupported(at, what));
    }
    if version != 1 && b.read(2) != 0 {
        return Err(unsupported(at, "this MPEG-4 Part 2 profile's tools"));
    }
    if b.bit() {
        return Err(unsupported(at, "scalable MPEG-4 Part 2 video"));
    }
    if b.overrun() {
        return Err(Error::Truncated { at });
    }
    Ok(Layer {
        time_bits: time_bits(sequence.ticks),
        sequence,
        sprite,
        matrices,
        quarter,
        resync,
        partitioned,
    })
}

/// A weighting matrix, or `default` where the stream sends none: its weights in zigzag order, up to
/// a 0, after which the last one goes on.
fn matrix(b: &mut Bits<'_>, default: &[u8; 64]) -> [u8; 64] {
    let mut m = *default;
    if !b.bit() {
        return m;
    }
    let [zigzag, ..] = &SCAN;
    let mut last = 0;
    let mut ended = false;
    for &at in zigzag {
        if !ended {
            match b.read(8) as u8 {
                0 => ended = true,
                w => last = w,
            }
        }
        if let Some(m) = m.get_mut(usize::from(at)) {
            *m = last;
        }
    }
    m
}

/// A picture's header.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Header {
    pub(crate) kind: PictureType,
    /// Seconds gone by since the last picture's, and ticks within the second.
    pub(crate) seconds: u32,
    pub(crate) ticks: u32,
    /// Whether the picture has any data: one without repeats the last.
    pub(crate) coded: bool,
    /// Whether the means of samples are rounded down in place of up.
    pub(crate) round_down: bool,
    /// From which quantiser on an intra block's DC term is coded with its other coefficients.
    pub(crate) dc_limit: u8,
    pub(crate) top_field_first: bool,
    /// Whether every block takes the alternate vertical scan.
    pub(crate) vertical_scan: bool,
    pub(crate) warp: Option<warp::Warp>,
    pub(crate) quant: u8,
    /// The range of forward and backward vectors, from 1 to 7.
    pub(crate) range: [u8; 2],
}

/// The quantiser from which on DC terms are coded with the others, by the header's three bits.
pub(crate) const DC_LIMITS: [u8; 8] = [32, 13, 15, 17, 19, 21, 23, 0];

/// Reads a picture's header from `b`, which is left at its first macroblock.
pub(crate) fn picture(b: &mut Bits<'_>, layer: &Layer, at: u64) -> Result<Header, Error> {
    let kind = match b.read(2) {
        0 => PictureType::I,
        1 => PictureType::P,
        2 => PictureType::B,
        _ => PictureType::S,
    };
    let mut seconds = 0;
    while b.bit() {
        seconds += 1;
    }
    b.skip(1);
    let ticks = b.read(layer.time_bits);
    b.skip(1);
    let mut h = Header {
        kind,
        seconds,
        ticks,
        coded: b.bit(),
        round_down: false,
        dc_limit: 0,
        top_field_first: false,
        vertical_scan: false,
        warp: None,
        quant: 0,
        range: [1; 2],
    };
    if !h.coded {
        return whole(b, h, at);
    }
    let moving = matches!(kind, PictureType::P | PictureType::S);
    if kind == PictureType::S && layer.sprite.is_none() {
        return Err(Error::Invalid {
            at,
            what: "an MPEG-4 Part 2 sprite picture in a stream without them",
        });
    }
    h.round_down = moving && b.bit();
    h.dc_limit = DC_LIMITS.get(b.read(3) as usize).copied().unwrap_or(0);
    if layer.sequence.interlaced {
        h.top_field_first = b.bit();
        h.vertical_scan = b.bit();
    }
    if let (PictureType::S, Some(sprite)) = (kind, layer.sprite) {
        h.warp = Some(warp::read(b, sprite, &layer.sequence, at)?);
    }
    h.quant = b.read(5) as u8;
    let [forward, backward] = &mut h.range;
    if kind != PictureType::I {
        *forward = b.read(3) as u8;
    }
    if kind == PictureType::B {
        *backward = b.read(3) as u8;
    }
    if h.quant == 0 || h.range.contains(&0) {
        return Err(Error::Invalid {
            at,
            what: "an MPEG-4 Part 2 quantiser or vector range of 0",
        });
    }
    whole(b, h, at)
}

/// `h`, if `b` held all of it.
fn whole(b: &Bits<'_>, h: Header, at: u64) -> Result<Header, Error> {
    if b.overrun() {
        return Err(Error::Truncated { at });
    }
    Ok(h)
}
