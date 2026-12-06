//! Joint stereo (`docs/observations/mp3-stereo.md`): mid/side, and intensity stereo, which
//! gives both channels the left (mid) channel's lines times a pair of ratios from the right
//! channel's scale factor, from the band after the right channel's last value on (each
//! window's own, in short blocks).

use pieria_core::Error;

use crate::header::Header;
use crate::scalefactors::ScaleFactors;
use crate::side::Granule;
use crate::spectrum::Bands;
use crate::tables::stereo::{INTENSITY, INTENSITY_LSF, MID_SIDE};

/// Applies the frame's joint stereo to one granule's two channels of lines (in the stream's
/// order). `right` and `sf` are the right channel's side information and scale factors.
pub(crate) fn joint(
    header: &Header,
    right: &Granule,
    sf: &ScaleFactors,
    bands: &Bands,
    lines: &mut [[f32; 576]; 2],
) -> Result<(), Error> {
    let ms = header.mode_extension & 2 != 0;
    if header.mode_extension & 1 == 0 {
        if ms {
            mid_side(lines, 0, 576);
        }
        return Ok(());
    }
    if right.block_type == 2 && right.mixed {
        return Err(Error::Unsupported {
            at: 0,
            what: "MP3 intensity stereo in mixed blocks",
        });
    }
    // MPEG-1's position 7 isn't intensity stereo. MPEG-2's every position is, as ffmpeg's
    // decoder has it; AudioToolbox's takes a band's largest as none (mp3-stereo.md).
    let ratio = |position: u8| -> Option<(f32, f32)> {
        if header.lsf() {
            let family = usize::from(right.scalefac_compress & 1);
            let (left, right) = INTENSITY_LSF
                .get(family)?
                .get(usize::from(position))
                .copied()?;
            let ratio = |steps: u8| (-f32::from(steps) / 4.0).exp2();
            Some((ratio(left), ratio(right)))
        } else {
            INTENSITY
                .get(usize::from(position))
                .map(|&(l, r)| (l as f32, r as f32))
        }
    };
    if right.block_type != 2 {
        let last = lines[1].iter().rposition(|&v| v != 0.0);
        let edge = |b: usize| usize::from(bands.edges.get(b).copied().unwrap_or(576));
        let start = last.map_or(0, |k| {
            (0..22).find(|&b| edge(b + 1) > k).map_or(22, |b| b + 1)
        });
        apply(lines, 0, edge(start), None, ms);
        for b in start..22 {
            let p = b.min(20);
            let pair = ratio(sf.long.get(p).copied().unwrap_or(0));
            apply(lines, edge(b), edge(b + 1), pair, ms);
        }
        return Ok(());
    }
    // Short blocks: each window on its own.
    for w in 0..3 {
        let mut k = 0;
        let mut spans = Vec::with_capacity(13);
        for &width in bands.widths {
            let width = usize::from(width);
            spans.push(k + w * width..k + (w + 1) * width);
            k += 3 * width;
        }
        let last = spans.iter().rposition(|s| {
            lines[1]
                .get(s.clone())
                .is_some_and(|v| v.iter().any(|&x| x != 0.0))
        });
        let start = last.map_or(0, |b| b + 1);
        for (b, span) in spans.into_iter().enumerate() {
            let pair = if b < start {
                None
            } else {
                let p = b.min(11);
                ratio(sf.short.get(p).and_then(|r| r.get(w)).copied().unwrap_or(0))
            };
            apply(lines, span.start, span.end, pair, ms);
        }
    }
    Ok(())
}

/// Lines `from` to `to`: intensity stereo with `pair`, else mid/side if it's on.
fn apply(lines: &mut [[f32; 576]; 2], from: usize, to: usize, pair: Option<(f32, f32)>, ms: bool) {
    let to = to.min(576);
    let [left, right] = lines;
    let (Some(left), Some(right)) = (left.get_mut(from..to), right.get_mut(from..to)) else {
        return;
    };
    let span = left.iter_mut().zip(right.iter_mut());
    match pair {
        Some((kl, kr)) => {
            for (l, r) in span {
                let m = *l;
                *l = m * kl;
                *r = m * kr;
            }
        }
        None if ms => {
            for (l, r) in span {
                let (m, s) = (*l, *r);
                *l = (m + s) * MID_SIDE as f32;
                *r = (m - s) * MID_SIDE as f32;
            }
        }
        None => {}
    }
}

fn mid_side(lines: &mut [[f32; 576]; 2], from: usize, to: usize) {
    let to = to.min(576);
    let [left, right] = lines;
    let (Some(left), Some(right)) = (left.get_mut(from..to), right.get_mut(from..to)) else {
        return;
    };
    for (l, r) in left.iter_mut().zip(right.iter_mut()) {
        let (m, s) = (*l, *r);
        *l = (m + s) * MID_SIDE as f32;
        *r = (m - s) * MID_SIDE as f32;
    }
}
