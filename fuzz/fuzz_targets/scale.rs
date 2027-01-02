//! Scales any bytes as a picture with `pieria-scale`, at sizes, a depth, a range, chroma places,
//! a filter and a change of colours the first bytes choose, some of them refused: nothing panics,
//! a picture comes out whole, the vector code gives its twins' bytes, as does every count of
//! threads and the picture read a row at a time, some of its rows made as they are asked for, and where colours are kept samples here and there
//! are as near as integers allow to the filters' sums in 64-bit floats, put out with 8 bits and
//! with 10. The bytes are turned as a plane too, by each quarter and mirrored: every sample comes
//! where a turn worked out a sample at a time puts it, and the turn that undoes it gives them back.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_core::{Limits, Threads};
use pieria_scale::{Colour, Filter, Making, Matrix, Rows, Scaler, Settings, Transfer, Turn, twins};

fuzz_target!(|data: &[u8]| {
    let Some((&[w, h, to_w, to_h, form, sited], bytes)) = data.split_first_chunk::<6>() else {
        return;
    };
    turned([w, h], (form, sited), bytes);
    let output = [to_w, to_h].map(u32::from);
    // Widths up to 1,020, and as often one near the output's.
    let wide = u32::from(w) * if form & 1 == 0 { 1 } else { 4 };
    let place = |at: u8| f32::from(sited >> at & 3) / if form & 32 == 0 { 3.0 } else { 2.0 };
    let settings = Settings {
        input: [wide, u32::from(h)],
        output,
        depth: if form & 2 == 0 { 8 } else { 10 },
        full_range: form & 4 != 0,
        siting: [[place(0), place(2)], [place(4), place(6)]],
        filter: if form & 8 == 0 {
            Filter::Bicubic
        } else {
            Filter::Bilinear
        },
        colour: colour(form >> 6, bytes),
    };
    let Ok(scalers) = twins::scalers(&settings, &Limits::default()) else {
        return;
    };
    let chroma = |[w, h]: [u32; 2]| 2 * w.div_ceil(2) * h.div_ceil(2);
    let samples = |size: [u32; 2]| (size[0] * size[1] + chroma(size)) as usize;
    let given = samples(settings.input) * if settings.depth > 8 { 2 } else { 1 };
    // The bytes over and over, turned a little each time, or the extremes they choose between.
    let picture: Vec<u8> = (0..given)
        .map(|i| {
            let byte = bytes.get(i % bytes.len().max(1)).copied().unwrap_or(0);
            match form & 16 {
                0 => byte.wrapping_add((i / bytes.len().max(1)) as u8),
                _ => (byte >> (i % 7) & 1) * 255,
            }
        })
        .collect();
    let by_row = ByRow(&settings, &picture);
    let lent = match settings.depth {
        8 => apart(settings.input, &picture),
        _ => Vec::new(),
    };
    let mut first: Option<Vec<u8>> = None;
    for mut scaler in scalers {
        // Read a row at a time it's the same picture.
        let mut rows = Vec::new();
        assert!(scaler.rows(&by_row, &mut rows).is_ok());
        let mut out = Vec::new();
        assert!(scaler.picture(&picture, &mut out).is_ok());
        assert_eq!(out.len(), samples(output));
        assert!(rows == out, "{settings:?}");
        // And so it is with its rows lent, or with Cb and Cr put out apart, in another order.
        if settings.depth == 8 {
            assert!(scaler.rows(&Lent(&by_row, &lent), &mut rows).is_ok());
            assert!(rows == out, "{settings:?}");
        }
        if scaler.set_planes(true) {
            assert!(scaler.rows(&Lent(&by_row, &lent), &mut rows).is_ok());
            assert!(rows == apart(output, &out), "{settings:?}");
        }
        match &first {
            Some(first) => assert!(*first == out, "{settings:?}"),
            None => first = Some(out),
        }
    }
    if settings.colour != Colour::Keep {
        // Shared among threads it's the same picture.
        let threads = Threads::new(1 + usize::from(sited % 5));
        let mut scaler = Scaler::threaded(&settings, threads, &Limits::default()).unwrap();
        let mut out = Vec::new();
        assert!(scaler.picture(&picture, &mut out).is_ok());
        assert_eq!(first.as_ref(), Some(&out));
        assert!(scaler.rows(&by_row, &mut out).is_ok());
        assert_eq!(first.as_ref(), Some(&out));
    }
    let Some(out) = first.filter(|_| settings.colour == Colour::Keep) else {
        return;
    };
    // Shared among threads it's the same picture, its Cb and Cr apart too.
    let hands = 2 + usize::from(sited % 5);
    let scaler = Scaler::new(&settings, &Limits::default()).unwrap();
    let mut scaler = twins::shared(scaler, &settings, hands);
    let mut shared = Vec::new();
    assert!(scaler.picture(&picture, &mut shared).is_ok());
    assert!(shared == out, "{settings:?} in {hands}");
    if scaler.set_planes(true) {
        assert!(scaler.rows(&by_row, &mut shared).is_ok());
        assert!(shared == apart(output, &out), "{settings:?} in {hands}");
    }
    // And so it is where only some of its rows are there.
    if let Some(parts) = scaler.parts() {
        let luma = settings.input[1] as usize;
        assert!(parts.iter().all(|part| part.end <= luma));
        let parts = parts.iter().map(|_| Made(Lent(&by_row, &lent), sited));
        assert!(scaler.made(parts.collect(), &mut shared).is_ok());
        assert!(shared == apart(output, &out), "{settings:?} in {hands}");
    }
    let deep = deep(&settings, &picture);
    assert_eq!(deep.len(), out.len());
    // The corners, the middle, and places the bytes choose.
    let some = bytes.iter().take(4).map(|&b| usize::from(b) * 997);
    for at in [0, out.len() / 2, out.len() - 1].into_iter().chain(some) {
        let at = at % out.len();
        let (got, exact) = (f64::from(out[at]), sum(&settings, &picture, at));
        assert!(
            (got - exact).abs() < 1.25,
            "{at}: {got} for {exact}, {settings:?}"
        );
        // The same of 10 bits, in steps of 8, but where 8 end.
        let chroma = at >= (output[0] * output[1]) as usize;
        let got = match (settings.full_range, chroma) {
            (false, _) => f64::from(deep[at]) / 4.0,
            (true, false) => f64::from(deep[at]) * 255.0 / 1023.0,
            (true, true) => (f64::from(deep[at]) - 512.0) * 255.0 / 1023.0 + 128.0,
        };
        assert!(
            (got - exact).abs() < 0.75 || exact <= 0.0 || exact >= 255.0,
            "{at}: {got} of 10 bits for {exact}, {settings:?}"
        );
    }
});

/// Turns `bytes` as a plane `w` wide and at most `h` high, lines `gap` samples apart, of samples
/// of 1, 2 or 4 bytes.
fn turned([w, h]: [u8; 2], (form, gap): (u8, u8), bytes: &[u8]) {
    match form >> 3 & 3 {
        0 => turned_plane::<1>([w, h], (form, gap), bytes),
        1 => turned_plane::<4>([w, h], (form, gap), bytes),
        _ => turned_plane::<2>([w, h], (form, gap), bytes),
    }
}

fn turned_plane<const N: usize>([w, h]: [u8; 2], (form, gap): (u8, u8), bytes: &[u8]) {
    let samples = bytes.as_chunks::<N>().0;
    let (w, stride) = (usize::from(w), usize::from(w) + usize::from(gap % 5));
    if w == 0 || samples.len() < w {
        return;
    }
    let h = usize::from(h).min((samples.len() - w) / stride + 1);
    let (rotation, mirrored) = ([0, 90, 180, -90][usize::from(form & 3)], form & 4 != 0);
    let turn = Turn::new(rotation, mirrored).unwrap();
    let mut out = vec![0; w * h * N];
    turn.plane::<N>((bytes, stride), [w, h], &mut out);
    let [wide, high] = turn.sides([w, h]);
    let placed = out.as_chunks::<N>().0;
    for (at, sample) in placed.iter().enumerate() {
        // Counterclockwise by a quarter, the last column becomes the first row.
        let (x, y) = (at % wide, at / wide);
        let (x, y) = match rotation {
            0 => (x, y),
            90 => (w - 1 - y, x),
            180 => (w - 1 - x, h - 1 - y),
            _ => (y, h - 1 - x),
        };
        let y = if mirrored { h - 1 - y } else { y };
        assert_eq!(*sample, samples[y * stride + x]);
    }
    let mut again = vec![0; out.len()];
    turn.back()
        .plane::<N>((&out, wide), [wide, high], &mut again);
    let again = again.as_chunks::<N>().0.chunks(w);
    assert!(
        again
            .enumerate()
            .all(|(y, line)| line == &samples[y * stride..][..w])
    );
}

/// The samples of `picture` put out with 10 bits, by the vector code as by its twins.
fn deep(settings: &Settings, picture: &[u8]) -> Vec<u16> {
    let scalers = twins::deep_scalers(settings, &Limits::default()).unwrap();
    let mut made = scalers.into_iter().map(|mut scaler| {
        let mut out = Vec::new();
        assert!(scaler.picture(picture, &mut out).is_ok());
        out
    });
    let first = made.next().unwrap();
    assert!(made.all(|out| out == first), "{settings:?}");
    let scaler = Scaler::deep(settings, &Limits::default()).unwrap();
    let mut out = Vec::new();
    let mut scaler = twins::shared(scaler, settings, 3);
    assert!(scaler.picture(picture, &mut out).is_ok());
    assert!(out == first, "{settings:?} in 3");
    let samples = first.as_chunks::<2>().0.iter();
    samples.map(|&s| u16::from_le_bytes(s) >> 6).collect()
}

/// A picture given a row at a time.
struct ByRow<'a>(&'a Settings, &'a [u8]);

impl Rows for ByRow<'_> {
    fn row(&self, chroma: bool, y: usize, out: &mut [u8]) {
        let [w, h] = self.0.input.map(|side| side as usize);
        let start = if chroma {
            w * h + y * w.next_multiple_of(2)
        } else {
            y * w
        };
        let at = start * if self.0.depth > 8 { 2 } else { 1 };
        out.copy_from_slice(&self.1[at..at + out.len()]);
    }
}

/// NV12's bytes `picture`, of `size`, as I420.
fn apart([w, h]: [u32; 2], picture: &[u8]) -> Vec<u8> {
    let (luma, chroma) = picture.split_at((w * h) as usize);
    let of = |channel| chroma.iter().skip(channel).step_by(2);
    luma.iter().chain(of(0)).chain(of(1)).copied().collect()
}

/// A picture that lends its rows out of its I420, where it has any.
struct Lent<'a>(&'a ByRow<'a>, &'a [u8]);

impl Rows for Lent<'_> {
    fn row(&self, chroma: bool, y: usize, out: &mut [u8]) {
        self.0.row(chroma, y, out);
    }

    fn line(&self, plane: usize, y: usize) -> Option<&[u8]> {
        self.there(plane, y)
    }
}

impl<'a> Lent<'a> {
    fn there(&self, plane: usize, y: usize) -> Option<&'a [u8]> {
        let [w, h] = self.0.0.input.map(|side| side as usize);
        let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
        let (start, wide) = match plane {
            0 => (0, w),
            _ => (w * h + (plane - 1) * cw * ch, cw),
        };
        self.1.get(start + y * wide..)?.get(..wide)
    }
}

/// The same of which some rows are lent and the others made.
struct Made<'a>(Lent<'a>, u8);

impl<'a> Making<'a> for Made<'a> {
    fn lent(&self, plane: usize, y: usize) -> Option<&'a [u8]> {
        let lent = self.1 >> (y % 8) & 1 == 0;
        lent.then(|| self.0.there(plane, y)).flatten()
    }

    fn make(&mut self, plane: usize, y: usize, out: &mut [u8]) {
        out.copy_from_slice(self.0.there(plane, y).unwrap());
    }
}

/// What the first bytes make of colours: numbers no matrix and no display has are among them.
fn colour(kind: u8, bytes: &[u8]) -> Colour {
    let part = |at: usize| bytes.get(at).map_or(0.2, |&b| f64::from(b) / 256.0);
    let [from, to] = [0, 2].map(|at| Matrix {
        kr: part(at),
        kb: part(at + 1),
    });
    let transfer = match kind {
        0 => return Colour::Keep,
        1 => return Colour::Matrix { from, to },
        2 => Transfer::Pq,
        _ => Transfer::Hlg,
    };
    // Up to 10,000 cd/m2 and a little further, with as many steps for dark light as for bright.
    let light = |at| 10.0f64.powf(4.1 * part(at));
    Colour::ToneMap {
        transfer,
        range: [light(0) / 100.0 - 0.01, light(1)],
        target: light(2),
    }
}

/// What the sample at `at` of the picture put out comes to.
fn sum(s: &Settings, picture: &[u8], at: usize) -> f64 {
    let luma = |[w, h]: [u32; 2]| (w * h) as usize;
    let chroma = at >= luma(s.output);
    let (every, start, at) = match chroma {
        true => (2, luma(s.input), at - luma(s.output)),
        false => (1, 0, at),
    };
    let sized = |side: u32| side.div_ceil(every) as usize;
    let [wide, high] = s.input.map(sized);
    let row = sized(s.output[0]) * every as usize;
    let (channel, to) = (at % every as usize, [at % row / every as usize, at / row]);
    // Every source sample along an axis that counts, and for how much.
    let taps = |axis: usize, count: usize| {
        let ratio = f64::from(s.input[axis]) / f64::from(s.output[axis]);
        let siting = s
            .siting
            .map(|s| if chroma { f64::from(s[axis]) } else { 0.0 });
        let every = f64::from(every);
        let place = every * to[axis] as f64 + siting[1] + 0.5;
        let place = (place * ratio - 0.5 - siting[0]) / every;
        let near = place.floor() as i64;
        let taps: Vec<(usize, f64)> = (near - 17..=near + 17)
            .map(|tap| {
                let x = ((tap as f64 - place) / ratio.max(1.0)).abs();
                let weight = match s.filter {
                    Filter::Bilinear => (1.0 - x).max(0.0),
                    Filter::Bicubic if x < 1.0 => (1.5 * x - 2.5) * x * x + 1.0,
                    Filter::Bicubic if x < 2.0 => ((-0.5 * x + 2.5) * x - 4.0) * x + 2.0,
                    Filter::Bicubic => 0.0,
                };
                (tap.clamp(0, count as i64 - 1) as usize, weight)
            })
            .collect();
        let all: f64 = taps.iter().map(|t| t.1).sum();
        taps.into_iter().map(move |(at, w)| (at, w / all))
    };
    let across: Vec<(usize, f64)> = taps(0, wide).collect();
    let mut sum = 0.0;
    for (y, down) in taps(1, high) {
        for &(x, by) in &across {
            let at = start + (y * wide + x) * every as usize + channel;
            let value = match s.depth {
                8 => f64::from(picture[at]),
                // The bits below the ten don't count.
                _ => f64::from(u16::from_le_bytes([picture[2 * at], picture[2 * at + 1]]) >> 6),
            };
            sum += value * down * by;
        }
    }
    let (middle, one) = (if chroma { 128.0 } else { 0.0 }, 255.0 / 1023.0);
    let sum = match (s.depth, s.full_range) {
        (8, _) => sum,
        (_, false) => sum / 4.0,
        (_, true) => (sum - 4.0 * middle) * one + middle,
    };
    sum.clamp(0.0, 255.0)
}
