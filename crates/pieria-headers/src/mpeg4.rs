//! What describing an MPEG-4 Part 2 video stream (DivX's and Xvid's) and timing its frames needs of
//! its headers. ISO sells the format's definition, so the fields were learned by observation, as
//! `docs/observations/mpeg4-part2.md` records; `pieria-mpeg4` decodes the rest.

use pieria_bits::BitReader;
use pieria_core::Error;

/// The start code of a visual object, whose header may describe the colours.
const VISUAL_OBJECT: u8 = 0xB5;
/// The start code of a picture.
const PICTURE: u8 = 0xB6;

/// How a picture is coded, by the two bits its header starts with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PictureType {
    /// From itself alone.
    I,
    /// From the reference picture before it.
    P,
    /// From the reference pictures before and after it: shown before the one after, which is
    /// decoded first.
    B,
    /// From the reference picture before it, which may be moved as a whole.
    S,
}

/// What the headers before a stream's pictures say of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Mpeg4Layer {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// A pixel's width to its height, where the header says.
    pub sample_aspect_ratio: Option<(u32, u32)>,
    /// How many ticks a second the pictures' times count.
    pub ticks: u32,
    /// Whether pictures may be interlaced.
    pub interlaced: bool,
    /// Whether every picture is shown in the order it's decoded in, where the header says.
    pub low_delay: Option<bool>,
    /// The colour primaries, transfer and matrix, as ITU-T H.273 code points, if described.
    pub colour: Option<(u8, u8, u8)>,
    /// Whether samples use the full range, if described.
    pub full_range: Option<bool>,
}

/// The start codes in `data` (`00 00 01` and a code byte), each with where it starts.
fn start_codes(data: &[u8]) -> impl Iterator<Item = (u8, usize)> + '_ {
    data.windows(4).enumerate().filter_map(|(i, w)| match w {
        [0, 0, 1, code] => Some((*code, i)),
        _ => None,
    })
}

/// Where each picture in `data` starts, its start code, with how it's coded.
pub fn pictures(data: &[u8]) -> impl Iterator<Item = (usize, PictureType)> + '_ {
    start_codes(data).filter_map(|(code, at)| {
        let first = data.get(at + 4).filter(|_| code == PICTURE)?;
        let kind = match first >> 6 {
            0 => PictureType::I,
            1 => PictureType::P,
            2 => PictureType::B,
            _ => PictureType::S,
        };
        Some((at, kind))
    })
}

/// The first layer header in `data` that reads, with the colours a visual object's header before
/// it gives.
pub fn find_layer(data: &[u8]) -> Option<Mpeg4Layer> {
    let mut colours = (None, None);
    for (code, at) in start_codes(data) {
        let body = data.get(at + 4..).unwrap_or_default();
        match code {
            VISUAL_OBJECT => colours = visual_object(body).unwrap_or_default(),
            0x20..=0x2F => {
                if let Some(read) = layer(body).ok().flatten() {
                    return Some(Mpeg4Layer {
                        full_range: colours.0,
                        colour: colours.1,
                        ..read
                    });
                }
            }
            PICTURE => return None,
            _ => {}
        }
    }
    None
}

/// A visual object header's range and colour description.
type Colours = (Option<bool>, Option<(u8, u8, u8)>);

fn visual_object(body: &[u8]) -> Result<Colours, Error> {
    let mut r = BitReader::new(body);
    if r.read_bit()? {
        r.skip_bits(7)?; // its version and priority
    }
    // Type 1 is video; then whether its signal is described.
    if r.read_bits(4)? != 1 || !r.read_bit()? {
        return Ok((None, None));
    }
    r.skip_bits(3)?; // the video format
    let full_range = Some(r.read_bit()?);
    if !r.read_bit()? {
        return Ok((full_range, None));
    }
    let mut code = || r.read_bits(8).map(|c| c as u8);
    Ok((full_range, Some((code()?, code()?, code()?))))
}

/// A layer header, up to whether pictures may be interlaced; none for a layer with a shape, whose
/// header goes on otherwise, or without a size or clock.
fn layer(body: &[u8]) -> Result<Option<Mpeg4Layer>, Error> {
    let mut r = BitReader::new(body);
    r.skip_bits(9)?;
    if r.read_bit()? {
        r.skip_bits(7)?; // the version and priority
    }
    let aspect = match r.read_bits(4)? {
        1 => (1, 1),
        2 => (12, 11),
        3 => (10, 11),
        4 => (16, 11),
        5 => (40, 33),
        15 => (r.read_bits(8)?, r.read_bits(8)?),
        _ => (0, 0),
    };
    let mut low_delay = None;
    if r.read_bit()? {
        r.skip_bits(2)?; // the chroma format
        low_delay = Some(r.read_bit()?);
        if r.read_bit()? {
            r.skip_bits(79)?; // the decoder's buffer
        }
    }
    if r.read_bits(2)? != 0 {
        return Ok(None);
    }
    r.skip_bits(1)?;
    let ticks = r.read_bits(16)? as u32;
    r.skip_bits(1)?;
    if r.read_bit()? {
        r.skip_bits(time_bits(ticks).into())?;
    }
    let mut side = || {
        r.skip_bits(1)?;
        r.read_bits(13)
    };
    let (width, height) = (side()? as u32, side()? as u32);
    r.skip_bits(1)?;
    let interlaced = r.read_bit()?;
    Ok(
        (width > 0 && height > 0 && ticks > 0).then_some(Mpeg4Layer {
            width,
            height,
            sample_aspect_ratio: Some((aspect.0 as u32, aspect.1 as u32))
                .filter(|&(w, h)| w > 0 && h > 0),
            ticks,
            interlaced,
            low_delay,
            colour: None,
            full_range: None,
        }),
    )
}

/// How many bits a picture's time within its second takes, counted in `ticks`: one at least.
fn time_bits(ticks: u32) -> u32 {
    (32 - ticks.saturating_sub(1).leading_zeros()).max(1)
}

impl Mpeg4Layer {
    /// Whether the picture of this layer that starts at `picture`, its start code, holds one: a
    /// header may stand for a picture left out, the one before it staying on show. True for a
    /// header that doesn't read.
    pub fn coded(&self, picture: &[u8]) -> bool {
        let read = |r: &mut BitReader<'_>| {
            r.skip_bits(2)?;
            while r.read_bit()? {}
            r.skip_bits(u64::from(time_bits(self.ticks)) + 2)?;
            r.read_bit()
        };
        read(&mut BitReader::new(picture.get(4..).unwrap_or_default())).unwrap_or(true)
    }
}

#[cfg(test)]
mod tests;
