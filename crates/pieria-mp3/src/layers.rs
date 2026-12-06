//! MPEG audio layers I and II (`docs/observations/mp2-layout.md`): each frame's bit
//! allocation, scale factors and quantized samples, read into subband samples for the
//! synthesis filter bank Layer III shares. Every table comes from `tables/layers.rs`, measured
//! by `tables/measure_layers.py`.
//!
//! A frame holds, after its header (and CRC): an allocation field for each subband and
//! channel (one for both channels from joint stereo's bound up); Layer II's scale factor
//! selection for each allocated subband and channel; their scale factors; then the samples,
//! slot by slot (Layer I) or three slots at a time (Layer II), subband by subband, channel by
//! channel, a sample shared from the bound up. A sample's code `c` of a class of `L` levels is
//! the value (2c - (L - 1)) / L, times its scale factor.

use pieria_core::Error;

use crate::bits::Bits;
use crate::header::Header;
use crate::tables::layers::{
    BOUNDS, Band, CLASSES, LAYER1_LAYOUT, LAYER2_LAYOUT_OF, LAYER2_LAYOUTS, SCALES, SELECTION,
};

/// A frame's subband samples: each channel's slots (12 for Layer I, 36 for Layer II).
pub(crate) type Slots = [[[f32; 32]; 36]; 2];

/// The allocation layout a frame uses.
fn layout(header: &Header) -> Result<&'static [Band], Error> {
    if header.layer == 1 {
        return Ok(&LAYER1_LAYOUT);
    }
    let rates = usize::from(header.lsf()) * 3 + usize::from(header.rate_index);
    let stereo = usize::from(header.channels() == 2);
    LAYER2_LAYOUT_OF
        .get(stereo)
        .and_then(|t| t.get(rates))
        .and_then(|t| t.get(usize::from(header.bitrate_index)))
        .and_then(|&n| LAYER2_LAYOUTS.get(usize::from(n)))
        .copied()
        .ok_or(Error::Unsupported {
            at: 0,
            what: "an MPEG audio Layer II bit rate and mode without a measured allocation",
        })
}

/// One allocated subband and channel: its class and the scale factor of each third of the
/// frame (Layer I uses the first).
#[derive(Debug, Clone, Copy, Default)]
struct Allocation {
    class: u8,
    scales: [u8; 3],
}

/// Reads a layer I or II frame's subband samples into `out`, `data` starting after the header
/// and any CRC, and gives how many slots it holds.
pub(crate) fn decode(header: &Header, data: &[u8], out: &mut Slots) -> Result<usize, Error> {
    let bands = layout(header)?;
    let channels = header.channels();
    let layer = usize::from(header.layer);
    let bound = if header.mode == 1 {
        BOUNDS
            .get(layer - 1)
            .and_then(|b| b.get(usize::from(header.mode_extension)))
            .map_or(32, |&b| usize::from(b))
    } else {
        32
    };
    let mut bits = Bits::new(data, 0);
    let mut alloc = [[Allocation::default(); 32]; 2];
    for (sb, &(width, classes)) in bands.iter().enumerate() {
        for ch in 0..channels {
            let class = if sb >= bound && ch == 1 {
                alloc_class(&alloc, 0, sb)
            } else {
                let index = bits.read(u32::from(width)) as usize;
                classes.get(index).copied().unwrap_or(0)
            };
            if let Some(a) = alloc.get_mut(ch).and_then(|a| a.get_mut(sb)) {
                a.class = class;
            }
        }
    }
    scale_factors(header, bands.len(), channels, &mut bits, &mut alloc);
    let slots = if header.layer == 1 { 12 } else { 36 };
    for ch_out in out.iter_mut() {
        for slot in ch_out.iter_mut() {
            *slot = [0.0; 32];
        }
    }
    samples(header, bands.len(), channels, bound, &mut bits, &alloc, out);
    Ok(slots)
}

/// Reads the scale factors of every allocated subband and channel: Layer I's one each, Layer
/// II's selection first, then the one, two or three it says, each third of the frame taking
/// the one `SELECTION` names.
fn scale_factors(
    header: &Header,
    bands: usize,
    channels: usize,
    bits: &mut Bits<'_>,
    alloc: &mut [[Allocation; 32]; 2],
) {
    let mut selection = [[0u8; 32]; 2];
    if header.layer == 2 {
        for sb in 0..bands {
            for (ch, chosen) in selection.iter_mut().enumerate().take(channels) {
                if alloc_class(alloc, ch, sb) != 0
                    && let Some(s) = chosen.get_mut(sb)
                {
                    *s = bits.read(2) as u8;
                }
            }
        }
    }
    for sb in 0..bands {
        for (ch, chosen) in selection.iter().enumerate().take(channels) {
            let Some(a) = alloc.get_mut(ch).and_then(|a| a.get_mut(sb)) else {
                continue;
            };
            if a.class == 0 {
                continue;
            }
            if header.layer == 1 {
                a.scales = [bits.read(6) as u8; 3];
                continue;
            }
            let pick = chosen
                .get(sb)
                .and_then(|&s| SELECTION.get(usize::from(s)))
                .copied()
                .unwrap_or([0, 1, 2]);
            let count = pick.iter().max().map_or(1, |&m| usize::from(m) + 1);
            let mut read = [0u8; 3];
            for r in read.iter_mut().take(count) {
                *r = bits.read(6) as u8;
            }
            for (part, &which) in a.scales.iter_mut().zip(&pick) {
                *part = read.get(usize::from(which)).copied().unwrap_or(0);
            }
        }
    }
}

fn alloc_class(alloc: &[[Allocation; 32]; 2], ch: usize, sb: usize) -> u8 {
    alloc.get(ch).and_then(|a| a.get(sb)).map_or(0, |a| a.class)
}

/// Reads the samples: Layer I's twelve slots one at a time, Layer II's 36 three at a time,
/// each group subband by subband, channel by channel, one code for both channels from the
/// bound up.
fn samples(
    header: &Header,
    bands: usize,
    channels: usize,
    bound: usize,
    bits: &mut Bits<'_>,
    alloc: &[[Allocation; 32]; 2],
    out: &mut Slots,
) {
    let per = if header.layer == 1 { 1 } else { 3 };
    for group in 0..12 {
        // Each third of a Layer II frame (four groups) has its own scale factor.
        let part = if header.layer == 1 { 0 } else { group / 4 };
        for sb in 0..bands {
            let mut shared = None;
            for ch in 0..channels {
                let Some(a) = alloc.get(ch).and_then(|a| a.get(sb)) else {
                    continue;
                };
                let Some(&(levels, width, grouped)) = CLASSES.get(usize::from(a.class)) else {
                    continue;
                };
                if a.class == 0 {
                    continue;
                }
                let codes = match shared {
                    Some(codes) if sb >= bound => codes,
                    _ => read_codes(bits, levels, width, grouped, per),
                };
                shared = Some(codes);
                let scale = a
                    .scales
                    .get(part)
                    .and_then(|&s| SCALES.get(usize::from(s)))
                    .copied()
                    .unwrap_or(0.0);
                let Some(ch_out) = out.get_mut(ch) else {
                    continue;
                };
                for (i, &code) in codes.iter().take(per).enumerate() {
                    let level = (2.0 * code as f32 - (levels - 1) as f32) / levels as f32;
                    if let Some(v) = ch_out.get_mut(group * per + i).and_then(|s| s.get_mut(sb)) {
                        *v = level * scale;
                    }
                }
            }
        }
    }
}

/// One group's codes: a grouped code of three samples' digits, lowest first, or `per` codes.
fn read_codes(bits: &mut Bits<'_>, levels: u32, width: u8, grouped: bool, per: usize) -> [u32; 3] {
    let mut codes = [0u32; 3];
    if grouped {
        let mut code = bits.read(u32::from(width));
        for c in codes.iter_mut().take(2) {
            *c = code % levels;
            code /= levels;
        }
        if let Some(last) = codes.last_mut() {
            *last = code;
        }
    } else {
        for c in codes.iter_mut().take(per) {
            *c = bits.read(u32::from(width));
        }
    }
    codes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grouped_codes_are_digits_lowest_first() {
        // 5 levels, 7 bits: 3 + 4·5 + 2·25 = 73.
        let data = [73u8 << 1, 0, 0, 0];
        let mut bits = Bits::new(&data, 0);
        assert_eq!(read_codes(&mut bits, 5, 7, true, 3), [3, 4, 2]);
        assert_eq!(bits.pos(), 7);
        // Ungrouped: three codes of 3 bits.
        let data = [0b1010_1100, 0b1000_0000, 0, 0];
        let mut bits = Bits::new(&data, 0);
        assert_eq!(read_codes(&mut bits, 7, 3, false, 3), [5, 3, 1]);
    }
}
