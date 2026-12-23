//! The atoms an MP4 or QuickTime sample description carries besides a codec's own, as Apple's
//! QuickTime File Format documents them: `colr`, `pasp` and `fiel`. Also VP9's `vpcC`, for the
//! colour it holds.

use pieria_headers::vp9::{VpConfig, parse_vp_config};
use pieria_mp4::Entry;

use crate::mkv::reduce;
use crate::report::Colour;

/// A `colr` atom of type `nclc` or `nclx`: its primaries, transfer function and matrix, as
/// ITU-T H.273 code points. Apple documents only `nclc`, which has nothing more; `nclx`'s range
/// isn't read, so it comes from the stream.
pub(super) fn colr(data: &[u8]) -> Option<Colour> {
    let (kind, rest) = data.split_first_chunk::<4>()?;
    if !matches!(kind, b"nclc" | b"nclx") {
        return None;
    }
    let (codes, _) = rest.split_first_chunk::<6>()?;
    let [p0, p1, t0, t1, m0, m1] = *codes;
    let code = |hi, lo| u8::try_from(u16::from_be_bytes([hi, lo])).unwrap_or(2);
    Some(Colour {
        primaries: code(p0, p1),
        transfer: code(t0, t1),
        matrix: code(m0, m1),
        full_range: None,
    })
}

/// VP9's configuration record, if `e` has one that reads.
pub(super) fn vpcc(e: &Entry) -> Option<VpConfig> {
    parse_vp_config(e.atom(b"vpcC")?).ok()
}

/// `colr`'s colour with the range `vpcc` gives, or without `colr` the colour `vpcc` specifies.
pub(super) fn with_vpcc(colr: Option<Colour>, vpcc: Option<VpConfig>) -> Option<Colour> {
    let Some(c) = vpcc else {
        return colr;
    };
    let full_range = Some(c.full_range);
    if let Some(own) = colr {
        return Some(Colour { full_range, ..own });
    }
    let [primaries, transfer, matrix] = c.described()?;
    Some(Colour {
        primaries,
        transfer,
        matrix,
        full_range,
    })
}

/// A `pasp` atom: the pixel's horizontal and vertical spacing.
pub(super) fn pasp(data: &[u8]) -> Option<(u32, u32)> {
    let (h, rest) = data.split_first_chunk::<4>()?;
    let (v, _) = rest.split_first_chunk::<4>()?;
    let (h, v) = (u32::from_be_bytes(*h), u32::from_be_bytes(*v));
    (h > 0 && v > 0).then(|| {
        let (h, v) = reduce(h.into(), v.into());
        (u32::try_from(h).unwrap_or(1), u32::try_from(v).unwrap_or(1))
    })
}

/// A `fiel` atom's field count: 1 for progressive frames, 2 for interlaced.
pub(super) fn fiel(data: &[u8]) -> Option<bool> {
    match data.first()? {
        1 => Some(false),
        2 => Some(true),
        _ => None,
    }
}
