//! Reading scale factors (`docs/observations/mp3-scale.md`). MPEG-1 gives each position one of
//! two lengths by `scalefac_compress`, and a second granule may take bands from the first
//! (`scfsi`); MPEG-2 and 2.5 give each position a length by `scalefac_compress` from the
//! measured tables, a right channel with intensity stereo by tables of its own.

use crate::bits::Bits;
use crate::side::Granule;
use crate::tables::lsf::{
    LSF_LONG, LSF_LONG_PREFLAG, LSF_MIXED, LSF_MIXED_PREFLAG, LSF_SHORT, LSF_SHORT_PREFLAG,
};
use crate::tables::lsf_intensity::{
    LSF_LONG_INTENSITY, LSF_LONG_INTENSITY_PREFLAG, LSF_MIXED_INTENSITY,
    LSF_MIXED_INTENSITY_PREFLAG, LSF_SHORT_INTENSITY, LSF_SHORT_INTENSITY_PREFLAG,
};
use crate::tables::scale::{MPEG1_LONG, MPEG1_MIXED, MPEG1_SHORT, SCFSI_BANDS, SLEN};

/// One granule and channel's scale factors.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct ScaleFactors {
    pub(crate) long: [u8; 22],
    pub(crate) short: [[u8; 3]; 13],
    /// MPEG-2 and 2.5: whether `scalefac_compress` asks for `PRETAB`.
    pub(crate) preflag: bool,
}

/// Where each position of a block kind goes: a long band, or a short band and window.
#[derive(Debug, Clone, Copy)]
enum Place {
    Long(usize),
    Short(usize, usize),
}

/// The positions of a granule's scale factors in stream order: long bands below 21; short
/// bands below 12, each band's three windows in turn; or a mixed block's `mixed_long` long
/// bands then short bands from `mixed_short` on.
fn places(g: &Granule, mixed_long: usize, mixed_short: usize) -> Vec<Place> {
    if g.block_type != 2 {
        return (0..21).map(Place::Long).collect();
    }
    let first = if g.mixed { mixed_short } else { 0 };
    let longs = if g.mixed { mixed_long } else { 0 };
    let shorts = (first..12).flat_map(|b| (0..3).map(move |w| Place::Short(b, w)));
    (0..longs).map(Place::Long).chain(shorts).collect()
}

fn set(sf: &mut ScaleFactors, place: Place, value: u8) {
    let slot = match place {
        Place::Long(b) => sf.long.get_mut(b),
        Place::Short(b, w) => sf.short.get_mut(b).and_then(|r| r.get_mut(w)),
    };
    if let Some(slot) = slot {
        *slot = value;
    }
}

/// MPEG-1: reads one granule and channel's scale factors. `previous` is the first granule's,
/// for the bands `scfsi` says the second takes from it (long blocks only).
pub(crate) fn mpeg1(
    bits: &mut Bits<'_>,
    g: &Granule,
    scfsi: Option<u8>,
    previous: &ScaleFactors,
) -> ScaleFactors {
    let (slen1, slen2) = SLEN
        .get(usize::from(g.scalefac_compress))
        .copied()
        .unwrap_or((0, 0));
    let which: &[u8] = match (g.block_type, g.mixed) {
        (2, false) => &MPEG1_SHORT,
        (2, true) => &MPEG1_MIXED,
        _ => &MPEG1_LONG,
    };
    let mut sf = ScaleFactors::default();
    for (place, &w) in places(g, 8, 3).into_iter().zip(which) {
        let len = u32::from(if w == 1 { slen1 } else { slen2 });
        if let (Some(flags), Place::Long(b)) = (scfsi, place) {
            let group = SCFSI_BANDS
                .windows(2)
                .position(|r| matches!(r, [lo, hi] if (*lo..*hi).contains(&b)));
            if let Some(group) = group
                && flags & (8 >> group) != 0
            {
                let v = previous.long.get(b).copied().unwrap_or(0);
                set(&mut sf, place, v);
                continue;
            }
        }
        let v = bits.read(len) as u8;
        set(&mut sf, place, v);
    }
    sf
}

/// MPEG-2 and 2.5: reads one granule and channel's scale factors. `intensity` is a right
/// channel with intensity stereo on.
pub(crate) fn lsf(
    bits: &mut Bits<'_>,
    g: &Granule,
    intensity: bool,
    mixed_long: usize,
) -> ScaleFactors {
    let (table, preflags) = match (g.block_type, g.mixed, intensity) {
        (2, false, false) => (&LSF_SHORT, &LSF_SHORT_PREFLAG),
        (2, false, true) => (&LSF_SHORT_INTENSITY, &LSF_SHORT_INTENSITY_PREFLAG),
        (2, true, false) => (&LSF_MIXED, &LSF_MIXED_PREFLAG),
        (2, true, true) => (&LSF_MIXED_INTENSITY, &LSF_MIXED_INTENSITY_PREFLAG),
        (_, _, false) => (&LSF_LONG, &LSF_LONG_PREFLAG),
        (_, _, true) => (&LSF_LONG_INTENSITY, &LSF_LONG_INTENSITY_PREFLAG),
    };
    let c = usize::from(g.scalefac_compress);
    let runs = table.get(c).copied().unwrap_or(0);
    let lengths = (0..4).flat_map(|i| {
        let run = (runs >> (16 * i)) & 0xFFFF;
        std::iter::repeat_n((run >> 8) as u32, (run & 0xFF) as usize)
    });
    let mut sf = ScaleFactors {
        preflag: preflags.get(c / 64).is_some_and(|m| m >> (c % 64) & 1 == 1),
        ..ScaleFactors::default()
    };
    for (place, len) in places(g, mixed_long, 3).into_iter().zip(lengths) {
        let v = bits.read(len) as u8;
        set(&mut sf, place, v);
    }
    sf
}
