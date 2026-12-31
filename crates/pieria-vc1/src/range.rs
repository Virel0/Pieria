//! Changes to whole pictures outside the macroblock layer: range reduction (clauses 8.1.1.4
//! and 8.3.4.11), range mapping (6.2.15 and 6.2.16) and intensity compensation (8.3.8).

use crate::frame::Frame;
use crate::output::Meta;

/// Doubles each sample's distance from 128, clamped.
fn up(samples: &mut [u8]) {
    for v in samples {
        *v = ((i32::from(*v) - 128) * 2 + 128).clamp(0, 255) as u8;
    }
}

/// Halves each sample's distance from 128.
fn down(samples: &mut [u8]) {
    for v in samples {
        *v = (((i32::from(*v) - 128) >> 1) + 128) as u8;
    }
}

/// Scales a reference frame to the range the picture predicting from it is coded at: down
/// where that picture is range reduced and the frame isn't, up the other way.
pub(crate) fn match_range(frame: &mut Frame, reduce: bool) {
    for plane in &mut frame.data {
        if reduce {
            down(plane);
        } else {
            up(plane);
        }
    }
}

/// Remaps a reference frame's samples for intensity compensation (figure 67).
pub(crate) fn intensity(frame: &mut Frame, lumscale: u8, lumshift: u8) {
    let [luma, chroma] = Remap::pair(lumscale, lumshift);
    let [y, cb, cr] = &mut frame.data;
    luma.apply(y);
    chroma.apply(cb);
    chroma.apply(cr);
}

/// What intensity compensation makes of a plane's samples: each times `scale`, plus `offset`,
/// over 64, clamped.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Remap {
    scale: i16,
    offset: i16,
}

impl Remap {
    /// Figure 67's for luma and for colour difference samples, of `LUMSCALE` and `LUMSHIFT`: six
    /// bits each, so that every value on the way fits 16 bits.
    pub(crate) fn pair(lumscale: u8, lumshift: u8) -> [Self; 2] {
        let (scale, shift) = (i16::from(lumscale & 63), i16::from(lumshift & 63));
        let (scale, offset) = if scale == 0 {
            let more = if shift > 31 { 128 * 64 } else { 0 };
            (-64, 255 * 64 - shift * 2 * 64 + more)
        } else {
            let shift = if shift > 31 { shift - 64 } else { shift };
            (scale + 32, shift * 64)
        };
        [offset + 32, 128 * 64 + 32 - scale * 128].map(|offset| Self { scale, offset })
    }

    /// Remaps `samples`.
    pub(crate) fn apply(self, samples: &mut [u8]) {
        for v in samples {
            let scaled = i16::from(*v).wrapping_mul(self.scale);
            *v = (scaled.wrapping_add(self.offset) >> 6).clamp(0, 255) as u8;
        }
    }
}

/// Writes `frame` as it goes out into `scratch`, where its samples change on the way: doubled
/// about 128 where the picture is range reduced, scaled where the entry point maps the range.
/// Returns whether they do.
pub(crate) fn on_the_way_out(frame: &Frame, meta: &Meta, scratch: &mut Frame) -> bool {
    if !meta.range_reduced && meta.range_map == [None, None] {
        return false;
    }
    scratch.clone_from(frame);
    if meta.range_reduced {
        scratch.data.iter_mut().for_each(|p| up(p));
    }
    let [y, uv] = meta.range_map;
    let map = |samples: &mut [u8], r: u8| {
        let r = i32::from(r) + 9;
        for v in samples {
            *v = ((((i32::from(*v) - 128) * r + 4) >> 3) + 128).clamp(0, 255) as u8;
        }
    };
    let [luma, cb, cr] = &mut scratch.data;
    if let Some(r) = y {
        map(luma, r);
    }
    if let Some(r) = uv {
        map(cb, r);
        map(cr, r);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::Remap;

    /// Figure 67 as the standard words it: `LUTY` and `LUTUV` at `i`.
    fn figure_67(lumscale: u8, lumshift: u8, i: i32) -> [u8; 2] {
        let (scale, shift) = (i32::from(lumscale), i32::from(lumshift));
        let (scale, shift) = if scale == 0 {
            let more = if shift > 31 { 128 * 64 } else { 0 };
            (-64, 255 * 64 - shift * 2 * 64 + more)
        } else if shift > 31 {
            (scale + 32, shift * 64 - 64 * 64)
        } else {
            (scale + 32, shift * 64)
        };
        let luma = (scale * i + shift + 32) >> 6;
        let chroma = (scale * (i - 128) + 128 * 64 + 32) >> 6;
        [luma, chroma].map(|v| v.clamp(0, 255) as u8)
    }

    #[test]
    fn remaps_every_sample_as_figure_67_at_every_scale_and_shift() {
        for (scale, shift) in (0..64).flat_map(|a| (0..64).map(move |b| (a, b))) {
            for (plane, remap) in Remap::pair(scale, shift).into_iter().enumerate() {
                let mut samples: Vec<u8> = (0..=255).collect();
                remap.apply(&mut samples);
                let right: Vec<u8> = (0..256)
                    .map(|i| figure_67(scale, shift, i)[plane])
                    .collect();
                assert_eq!(samples, right, "{scale} {shift}");
            }
        }
    }
}
