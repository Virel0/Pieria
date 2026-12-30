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
    let (luma, chroma) = intensity_tables(lumscale, lumshift);
    for (plane, data) in frame.data.iter_mut().enumerate() {
        let table = if plane == 0 { &luma } else { &chroma };
        for v in data {
            *v = table.get(usize::from(*v)).copied().unwrap_or(*v);
        }
    }
}

/// `LUTY` and `LUTUV` of figure 67.
pub(crate) fn intensity_tables(lumscale: u8, lumshift: u8) -> ([u8; 256], [u8; 256]) {
    let (scale, shift) = (i32::from(lumscale), i32::from(lumshift));
    let (i_scale, i_shift) = if scale == 0 {
        (
            -64,
            255 * 64 - shift * 2 * 64 + if shift > 31 { 128 * 64 } else { 0 },
        )
    } else {
        (
            scale + 32,
            if shift > 31 {
                shift * 64 - 64 * 64
            } else {
                shift * 64
            },
        )
    };
    let mut luma = [0u8; 256];
    let mut chroma = [0u8; 256];
    for (i, (y, c)) in luma.iter_mut().zip(&mut chroma).enumerate() {
        let i = i as i32;
        *y = ((i_scale * i + i_shift + 32) >> 6).clamp(0, 255) as u8;
        *c = ((i_scale * (i - 128) + 128 * 64 + 32) >> 6).clamp(0, 255) as u8;
    }
    (luma, chroma)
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
