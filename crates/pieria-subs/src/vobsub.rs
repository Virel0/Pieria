//! DVD subtitles (VobSub; `S_VOBSUB` in Matroska, `mp4s` with object type 0xE0 in MP4), from
//! the community's description of the sub-picture unit (`docs/decisions/vobsub-subtitles.md`).
//!
//! Each packet is one sub-picture unit: its size and the offset of its control sequences, then
//! the picture's two fields of run-length coded 2-bit pixels, then the control sequences, each a
//! delay and commands that start or stop the display, pick four of the track's sixteen palette
//! colours and their contrasts, and place the picture. The palette comes from the track: the
//! `palette:` line of the `.idx` file Matroska keeps as CodecPrivate, or Y′CbCr entries in MP4's
//! decoder configuration.

mod rle;

use pieria_core::{Error, Limits};

use crate::picture::{Packet, Picture, Rect, Rgba, charge};
use crate::ycbcr::{Matrix, to_rgb};

/// A control sequence's delay in nanoseconds: its units are 1024 ticks of the 90 kHz clock.
fn delay_ns(units: u16) -> i64 {
    i64::from(units) * 1024 * 1_000_000_000 / 90_000
}
/// The frame size assumed when the track doesn't give one: PAL DVD's.
const DEFAULT_SIZE: (u32, u32) = (720, 576);

/// A VobSub decoder: give it a track's packets in order with [`VobSub::decode`].
pub struct VobSub {
    limits: Limits,
    /// The track's sixteen colours, opaque.
    palette: [Rgba; 16],
    width: u32,
    height: u32,
    /// The pixels the last unit's area took to decode.
    peak: u64,
}

/// What a sub-picture unit's control sequences set.
#[derive(Default)]
struct Controls {
    start: Option<i64>,
    stop: Option<i64>,
    forced: bool,
    /// Palette entries for pixel values 0 to 3.
    colours: [u8; 4],
    /// Contrasts (opacity, 0 to 15) for pixel values 0 to 3.
    contrast: [u8; 4],
    /// Left, right, top and bottom, inclusive.
    area: Option<[u32; 4]>,
    /// Where the top and bottom fields' pixels start.
    fields: Option<[usize; 2]>,
}

impl VobSub {
    /// A decoder for a Matroska track whose CodecPrivate is `idx`: the `.idx` file's settings,
    /// of which the `size:` line (`720x576`) and the `palette:` line (sixteen RGB colours in
    /// hexadecimal) are read; a missing size is taken as 720 × 576 and missing colours as black.
    pub fn from_idx(idx: &[u8], limits: Limits) -> Self {
        let text = String::from_utf8_lossy(idx);
        let mut decoder = Self::new(DEFAULT_SIZE, limits);
        for line in text.lines() {
            let Some((key, value)) = line.split_once(':') else {
                continue;
            };
            match key.trim() {
                "size" => {
                    if let Some((w, h)) = value.trim().split_once('x')
                        && let (Ok(w), Ok(h)) = (w.trim().parse(), h.trim().parse())
                    {
                        (decoder.width, decoder.height) = (w, h);
                    }
                }
                "palette" => {
                    for (slot, colour) in decoder.palette.iter_mut().zip(value.split(',')) {
                        if let Ok(rgb) = u32::from_str_radix(colour.trim(), 16) {
                            let [_, r, g, b] = rgb.to_be_bytes();
                            *slot = [r, g, b, 255];
                        }
                    }
                }
                _ => {}
            }
        }
        decoder
    }

    /// A decoder for an MP4 track of `width` by `height` whose decoder configuration is
    /// `config`: sixteen entries of a zero byte then Y, Cr and Cb, turned into RGB by BT.601's
    /// matrix, as DVDs are standard definition.
    pub fn from_mp4(config: &[u8], width: u32, height: u32, limits: Limits) -> Self {
        let mut decoder = Self::new((width, height), limits);
        let (entries, _) = config.as_chunks::<4>();
        for (slot, &[_, y, cr, cb]) in decoder.palette.iter_mut().zip(entries) {
            let [r, g, b] = to_rgb(Matrix::Bt601, y, cb, cr);
            *slot = [r, g, b, 255];
        }
        decoder
    }

    fn new((width, height): (u32, u32), limits: Limits) -> Self {
        Self {
            limits,
            palette: [[0, 0, 0, 255]; 16],
            width,
            height,
            peak: 0,
        }
    }

    /// The pixels the last [`VobSub::decode`] decoded: its unit's area, or 0. A unit whose
    /// area would pass one allocation's limit is refused before it's decoded, so this never
    /// does; a fuzz target checks that.
    pub fn peak_work(&self) -> u64 {
        self.peak
    }

    /// The picture in `packet`'s sub-picture unit: shown from the packet's time plus the delay
    /// of the control sequence that starts it, until that of the one that stops it, or for the
    /// packet's duration, or until the next picture. A unit that never starts its display gives
    /// none. A unit that breaks the format is refused; the decoder can go on with the next.
    pub fn decode(&mut self, packet: &Packet<'_>) -> Result<Vec<Picture>, Error> {
        self.peak = 0;
        let data = packet.data;
        let [s0, s1, c0, c1] = *data.first_chunk::<4>().ok_or(Error::Truncated { at: 0 })?;
        let size = usize::from(u16::from_be_bytes([s0, s1]));
        let unit = data.get(..size).ok_or(Error::Truncated {
            at: data.len() as u64,
        })?;
        let controls = controls(unit, usize::from(u16::from_be_bytes([c0, c1])))?;
        let Some(start) = controls.start else {
            return Ok(Vec::new());
        };
        let rects = match (controls.area, controls.fields) {
            (Some(area), Some(fields)) => self.rect(unit, &controls, area, fields)?,
            _ => Vec::new(),
        };
        self.peak = rects.iter().map(|r| r.pixels.len() as u64).sum();
        let end = controls
            .stop
            .filter(|&stop| stop >= start)
            .or_else(|| packet.duration_ns.map(|d| d.max(start)));
        Ok(vec![Picture {
            start_ns: packet.pts_ns.saturating_add(start),
            end_ns: end.map(|e| packet.pts_ns.saturating_add(e)),
            width: self.width,
            height: self.height,
            rects,
        }])
    }

    /// The picture's rectangle: its display area's pixels from the two fields, coloured by the
    /// four palette entries and contrasts the controls chose.
    fn rect(
        &self,
        unit: &[u8],
        controls: &Controls,
        [left, right, top, bottom]: [u32; 4],
        [top_field, bottom_field]: [usize; 2],
    ) -> Result<Vec<Rect>, Error> {
        if right < left || bottom < top {
            return Ok(Vec::new());
        }
        let (width, height) = (right - left + 1, bottom - top + 1);
        let pixels = usize::try_from(u64::from(width) * u64::from(height)).unwrap_or(usize::MAX);
        charge(&mut 0, pixels, 4, &self.limits)?;
        let pixels = rle::decode(
            unit,
            [top_field, bottom_field],
            usize::try_from(width).unwrap_or(0),
            usize::try_from(height).unwrap_or(0),
        );
        let palette = std::array::from_fn::<Rgba, 4, _>(|value| {
            let entry = controls.colours.get(value).copied().unwrap_or(0);
            let [r, g, b, _] = self
                .palette
                .get(usize::from(entry))
                .copied()
                .unwrap_or([0, 0, 0, 255]);
            let contrast = controls.contrast.get(value).copied().unwrap_or(0);
            if contrast == 0 {
                crate::picture::TRANSPARENT
            } else {
                [r, g, b, contrast * 17]
            }
        });
        Ok(vec![Rect {
            x: left,
            y: top,
            width,
            height,
            pixels,
            palette: palette.to_vec(),
            forced: controls.forced,
        }])
    }
}

/// Reads the control sequences from `offset`: each a delay in 1024ths of the 90 kHz clock, the
/// offset of the next sequence (its own for the last), and commands up to 0xFF. A start or stop
/// takes its sequence's delay; later starts and stops are left for the display's next turn,
/// which this decoder doesn't show.
fn controls(unit: &[u8], mut offset: usize) -> Result<Controls, Error> {
    let mut controls = Controls::default();
    loop {
        let at = offset as u64;
        let [d0, d1, n0, n1] = *unit
            .get(offset..)
            .and_then(<[u8]>::first_chunk::<4>)
            .ok_or(Error::Truncated { at })?;
        let delay = delay_ns(u16::from_be_bytes([d0, d1]));
        commands(unit, offset + 4, delay, &mut controls)?;
        let next = usize::from(u16::from_be_bytes([n0, n1]));
        // The last sequence points at itself; each other lies past the one before, so a loop of
        // offsets can't run for ever.
        if next <= offset {
            return Ok(controls);
        }
        offset = next;
    }
}

/// The `N` bytes of arguments after the command at `i`.
fn arguments<const N: usize>(unit: &[u8], i: usize) -> Result<[u8; N], Error> {
    unit.get(i + 1..)
        .and_then(<[u8]>::first_chunk::<N>)
        .copied()
        .ok_or(Error::Truncated { at: i as u64 })
}

/// A display area's left, right, top and bottom: four 12-bit numbers.
fn area([a, b, c, d, e, f]: [u8; 6]) -> [u32; 4] {
    let first = |hi: u8, lo: u8| u32::from(hi) << 4 | u32::from(lo >> 4);
    let second = |hi: u8, lo: u8| u32::from(hi & 0x0F) << 8 | u32::from(lo);
    [first(a, b), second(b, c), first(d, e), second(e, f)]
}

/// Four nibbles for pixel values 0 to 3, which the bytes hold as 3, 2, 1 and 0.
fn nibbles([a, b]: [u8; 2]) -> [u8; 4] {
    [b & 0x0F, b >> 4, a & 0x0F, a >> 4]
}

/// Reads one control sequence's commands from `i` up to its end command.
fn commands(unit: &[u8], mut i: usize, delay: i64, controls: &mut Controls) -> Result<(), Error> {
    loop {
        let command = *unit.get(i).ok_or(Error::Truncated { at: i as u64 })?;
        let used = match command {
            0x00 | 0x01 => {
                controls.forced |= command == 0x00;
                controls.start.get_or_insert(delay);
                0
            }
            0x02 => {
                if controls.start.is_some() {
                    controls.stop.get_or_insert(delay);
                }
                0
            }
            0x03 => {
                controls.colours = nibbles(arguments(unit, i)?);
                2
            }
            0x04 => {
                controls.contrast = nibbles(arguments(unit, i)?);
                2
            }
            0x05 => {
                controls.area = Some(area(arguments(unit, i)?));
                6
            }
            0x06 => {
                let [a, b, c, d] = arguments(unit, i)?;
                controls.fields = Some([
                    usize::from(u16::from_be_bytes([a, b])),
                    usize::from(u16::from_be_bytes([c, d])),
                ]);
                4
            }
            // Colour and contrast changes within the area, passed over: their size counts
            // itself.
            0x07 => usize::from(u16::from_be_bytes(arguments(unit, i)?)),
            0xFF => return Ok(()),
            _ => {
                return Err(Error::Invalid {
                    at: i as u64,
                    what: "an unknown sub-picture control command",
                });
            }
        };
        i += 1 + used;
    }
}

#[cfg(test)]
mod tests;
