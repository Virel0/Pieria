//! Whole 4:2:0 pictures: a base layer composed into IPT-PQ-c2 ([`compose`]), and that turned
//! into HDR10's 10-bit narrow-range BT.2020 Y'CbCr ([`to_hdr10`]).
//!
//! Chroma sits as CCM's luma downsampling filter assumes (H.273's `chroma_sample_loc_type` 0):
//! chroma sample (i, j) beside luma sample (2i, 2j), half way down to the next row. Each output
//! luma sample takes P and T interpolated bilinearly at its place; each output chroma sample
//! takes I through the same downsampling filter regression mapping uses.

use pieria_core::{Error, Limits};

use crate::{Composer, Conversion};

/// A 4:2:0 picture: its luma and two chroma planes of code values, row by row, the chroma
/// planes half as wide and high as the luma, rounded up.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picture {
    /// Its width and height in luma samples.
    pub size: [u32; 2],
    /// Luma (or I), then the two chroma planes (Cb and Cr, or P and T).
    pub planes: [Vec<u16>; 3],
}

impl Picture {
    /// The chroma planes' width and height.
    pub fn chroma_size(&self) -> [u32; 2] {
        self.size.map(|s| s.div_ceil(2))
    }

    /// Refuses a picture with no samples or planes of the wrong lengths.
    fn check(&self) -> Result<(), Error> {
        let [w, h] = self.size.map(u64::from);
        let [cw, ch] = self.chroma_size().map(u64::from);
        let lengths = [w * h, cw * ch, cw * ch];
        let right = self
            .planes
            .iter()
            .zip(lengths)
            .all(|(p, n)| u64::try_from(p.len()).is_ok_and(|l| l == n));
        if w == 0 || h == 0 || !right {
            return Err(Error::Invalid {
                at: 0,
                what: "a picture whose planes don't match its size",
            });
        }
        Ok(())
    }
}

/// CCM 5.4.2.3.3's luma downsampling at chroma sample `at` (i across, j down): [1 2 1] across
/// row 2j and row 2j + 1, each rounded, then their mean rounded. Samples past an edge repeat it,
/// whatever `at` is.
pub fn luma_at_chroma(luma: &[u16], size: [u32; 2], at: [u32; 2]) -> u16 {
    let [w, h] = size.map(|s| u64::from(s.max(1)));
    let [i, j] = at.map(u64::from);
    let sample = |x: u64, y: u64| {
        let at = y.min(h - 1) * w + x.min(w - 1);
        let at = usize::try_from(at).unwrap_or(usize::MAX);
        u32::from(luma.get(at).copied().unwrap_or(0))
    };
    let x = 2 * i;
    let row =
        |y: u64| (sample(x.saturating_sub(1), y) + 2 * sample(x, y) + sample(x + 1, y) + 2) >> 2;
    let v = (row(2 * j) + row(2 * j + 1) + 1) >> 1;
    u16::try_from(v).unwrap_or(u16::MAX)
}

/// The base layer picture `bl` composed into IPT-PQ-c2 at the composer's HDR depth.
pub fn compose(composer: &Composer, bl: &Picture, limits: &Limits) -> Result<Picture, Error> {
    bl.check()?;
    planes_within(bl, limits)?;
    let top = (1u32 << composer.bl_bit_depth()) - 1;
    let table: Vec<u16> = (0..=top)
        .map(|s| composer.luma(u16::try_from(s).unwrap_or(u16::MAX)))
        .collect();
    let i_plane = bl.planes[0]
        .iter()
        .map(|&s| {
            let at = usize::from(s).min(table.len().saturating_sub(1));
            table.get(at).copied().unwrap_or(0)
        })
        .collect();
    // CCM's samples have BL_bit_depth bits, so it doesn't say whether larger ones are clamped
    // before or after the downsampling; before keeps one wild sample from moving its
    // neighbours' averages.
    let largest = u16::try_from(top).unwrap_or(u16::MAX);
    let luma: Vec<u16> = bl.planes[0].iter().map(|&s| s.min(largest)).collect();
    let [cw, ch] = bl.chroma_size();
    let mut p = Vec::with_capacity(bl.planes[1].len());
    let mut t = Vec::with_capacity(bl.planes[2].len());
    let mut chroma = bl.planes[1].iter().zip(&bl.planes[2]);
    for j in 0..ch {
        for i in 0..cw {
            let Some((&cb, &cr)) = chroma.next() else {
                break;
            };
            let s0 = luma_at_chroma(&luma, bl.size, [i, j]);
            let [pv, tv] = composer.chroma([s0, cb, cr]);
            p.push(pv);
            t.push(tv);
        }
    }
    Ok(Picture {
        size: bl.size,
        planes: [i_plane, p, t],
    })
}

/// A composed picture `ipt` (codes of the depth `conversion` was made for) as HDR10: 10-bit
/// narrow-range BT.2020 Y'CbCr, PQ-coded, chroma sited as the input's.
pub fn to_hdr10(conversion: &Conversion, ipt: &Picture, limits: &Limits) -> Result<Picture, Error> {
    ipt.check()?;
    planes_within(ipt, limits)?;
    let [w, h] = ipt.size;
    let csize = ipt.chroma_size();
    let [ip, pp, tp] = &ipt.planes;
    let mut y_plane = Vec::with_capacity(ip.len());
    for (y, row) in (0..h).zip(ip.chunks(usize::try_from(w).unwrap_or(usize::MAX))) {
        for (x, &i) in (0..w).zip(row) {
            let at = [f64::from(x) / 2.0, (f64::from(y) - 0.5) / 2.0];
            let c = [pp, tp].map(|plane| bilinear(plane, csize, at));
            let e = conversion.ycbcr([f64::from(i), c[0], c[1]]);
            y_plane.push(luma_code(e[0]));
        }
    }
    let [cw, ch] = csize;
    let mut cb = Vec::with_capacity(pp.len());
    let mut cr = Vec::with_capacity(tp.len());
    let mut chroma = pp.iter().zip(tp);
    for j in 0..ch {
        for i in 0..cw {
            let Some((&p, &t)) = chroma.next() else {
                break;
            };
            let i_value = luma_at_chroma(ip, ipt.size, [i, j]);
            let e = conversion.ycbcr([f64::from(i_value), f64::from(p), f64::from(t)]);
            cb.push(chroma_code(e[1]));
            cr.push(chroma_code(e[2]));
        }
    }
    Ok(Picture {
        size: ipt.size,
        planes: [y_plane, cb, cr],
    })
}

/// Refuses a picture with more samples in a plane than `limits` allow.
fn planes_within(picture: &Picture, limits: &Limits) -> Result<(), Error> {
    let [w, h] = picture.size.map(u64::from);
    limits.elements(w * h, 0)?;
    limits.allocation(w * h * 2, 0)?;
    Ok(())
}

/// A plane of `size` at a place in its samples, interpolated bilinearly; edges repeat.
fn bilinear(plane: &[u16], size: [u32; 2], at: [f64; 2]) -> f64 {
    let [w, h] = size.map(|s| i64::from(s.max(1)));
    let get = |x: i64, y: i64| {
        let i = y.clamp(0, h - 1) * w + x.clamp(0, w - 1);
        f64::from(
            usize::try_from(i)
                .ok()
                .and_then(|i| plane.get(i))
                .copied()
                .unwrap_or(0),
        )
    };
    let [fx, fy] = at.map(f64::floor);
    let (dx, dy) = (at[0] - fx, at[1] - fy);
    let (x, y) = (fx as i64, fy as i64);
    let top = get(x, y) * (1.0 - dx) + get(x + 1, y) * dx;
    let bottom = get(x, y + 1) * (1.0 - dx) + get(x + 1, y + 1) * dx;
    top * (1.0 - dy) + bottom * dy
}

/// E'Y as a 10-bit narrow-range code (BT.2100 table 9): 876 E'Y + 64, rounded.
fn luma_code(e: f64) -> u16 {
    ((876.0 * e + 64.0 + 0.5).floor().clamp(0.0, 1023.0)) as u16
}

/// E'Cb or E'Cr as a 10-bit narrow-range code: 896 E' + 512, rounded.
fn chroma_code(e: f64) -> u16 {
    ((896.0 * e + 512.0 + 0.5).floor().clamp(0.0, 1023.0)) as u16
}

#[cfg(test)]
mod tests;
