//! Offsets worked out a block of lines at a time, in plain Rust: the twins of the vector code in
//! [`crate::simd`].

use crate::plane::{Sample, lines, lines_mut};

/// Lines of samples to offset or copy: where the first begins in what is read and in what is
/// written, how far apart they are, how long and how many.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Area {
    pub(crate) at: usize,
    pub(crate) to: usize,
    pub(crate) stride: usize,
    pub(crate) w: usize,
    pub(crate) lines: usize,
}

impl Area {
    /// Line `line` of `src`, its two neighbours, which lie `away` from it, and its place in
    /// `out`; None where one isn't whole.
    #[inline(always)]
    pub(crate) fn line<'a, 'b, S>(
        &self,
        line: usize,
        src: &'a [S],
        out: &'b mut [S],
        away: [isize; 2],
    ) -> Option<([&'a [S]; 3], &'b mut [S])> {
        let first = self.at + line * self.stride;
        let get = |away: isize| {
            let from = first.checked_add_signed(away)?;
            src.get(from..from + self.w)
        };
        let near = [get(0)?, get(away[0])?, get(away[1])?];
        let to = self.to + line * self.stride;
        Some((near, out.get_mut(to..to + self.w)?))
    }
}

/// [`edge_line`] for the samples of `area`, whose neighbours lie `away` from them. The twin of
/// [`simd::edge_lines`].
pub(crate) fn edge_lines<S: Sample>(
    src: &[S],
    out: &mut [S],
    area: Area,
    away: [isize; 2],
    offsets: [i16; 4],
    most: i16,
) {
    for line in 0..area.lines {
        if let Some((near, out)) = area.line(line, src, out, away) {
            edge_line(near, out, offsets, most);
        }
    }
}

/// [`edge_offset`] for samples `s` whose neighbours are `n0` and `n1`. The twin of
/// [`simd::edge_line`].
pub(crate) fn edge_line<S: Sample>(
    [s, n0, n1]: [&[S]; 3],
    out: &mut [S],
    [valley, up, down, peak]: [i16; 4],
    most: i16,
) {
    let sign = |a: S, b: S| i16::from(a > b) - i16::from(a < b);
    for (((o, &v), &a), &b) in out.iter_mut().zip(s).zip(n0).zip(n1) {
        let e = sign(v, a) + sign(v, b);
        // A pick of each offset by a mask, which the compiler turns into vectors.
        let pick = |of: i16, offset: i16| offset & -i16::from(e == of);
        let offset = pick(-2, valley) | pick(-1, up) | pick(1, down) | pick(2, peak);
        *o = S::from_short((v.short() + offset).clamp(0, most));
    }
}

/// [`band_line`] for the samples of `area`. The twin of [`simd::band_lines`].
pub(crate) fn band_lines<S: Sample>(
    src: &[S],
    out: &mut [S],
    area: Area,
    position: u8,
    offsets: [i16; 4],
    bit_depth: u32,
) {
    let to = lines_mut(out, area.to, area.stride, area.w);
    let from = lines(src, area.at, area.stride, area.w);
    for (out, src) in to.zip(from).take(area.lines) {
        band_line(src, out, position, offsets, bit_depth);
    }
}

/// [`band_offset`] for a line.
pub(crate) fn band_line<S: Sample>(
    s: &[S],
    out: &mut [S],
    position: u8,
    [o0, o1, o2, o3]: [i16; 4],
    bit_depth: u32,
) {
    let shift = bit_depth - 5;
    let most = (1i16 << bit_depth) - 1;
    for (o, &s) in out.iter_mut().zip(s) {
        let v = s.short();
        // How many bands past the first offset's, the last band followed by the first.
        let band = ((v >> shift) - i16::from(position)) & 31;
        // A pick of each offset by a mask, which the compiler turns into vectors.
        let pick = |of: i16, offset: i16| offset & -i16::from(band == of);
        let offset = pick(0, o0) | pick(1, o1) | pick(2, o2) | pick(3, o3);
        *o = S::from_short((v + offset).clamp(0, most));
    }
}
