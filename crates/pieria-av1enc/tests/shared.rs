//! Pictures read where someone else holds them, with samples past each row's end, are coded
//! as the same pictures handed over, whatever the size, the groups and the threads; those
//! that don't hold all of the encoder's size are refused.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use std::sync::Arc;

use pieria_av1enc::{Encoded, Gop, Picture, Preset, Settings, Shared, Tiling};
use pieria_core::{Limits, Threads};

/// Three planes, and how far apart each one's rows start.
#[derive(Debug)]
struct Held([(Vec<u8>, usize); 3]);

impl Shared for Held {
    fn plane(&self, plane: usize) -> (&[u8], usize) {
        let (samples, stride) = &self.0[plane];
        (samples, *stride)
    }
}

/// `plane`, rows of `width` samples, with `past` more after each but the last.
fn held(plane: &[u16], width: usize, past: usize) -> (Vec<u8>, usize) {
    let mut out = Vec::new();
    for row in plane.chunks(width) {
        out.extend(row.iter().map(|&s| s as u8));
        out.extend(vec![213; past]);
    }
    out.truncate(out.len() - past);
    (out, width + past)
}

fn gop(settings: Settings, (between, threads): (u32, usize)) -> Gop {
    Gop::tiled(settings, 6, &Tiling::default(), &Limits::default())
        .unwrap()
        .with_preset(Preset::LIVE)
        .with_threads(Threads::new(threads))
        .with_between(between)
}

fn settings(width: u32, height: u32, bit_depth: u8) -> Settings {
    Settings {
        width,
        height,
        bit_depth,
        quantizer: 90,
    }
}

#[test]
fn pictures_read_where_they_lie_are_coded_as_those_handed_over() {
    for (width, height) in [(128, 64), (135, 71)] {
        let settings = settings(width, height, 8);
        let (w, half) = (width as usize, width.div_ceil(2) as usize);
        for with in [(1, 1), (2, 1), (2, 4), (4, 3)] {
            let (mut own, mut shared) = (gop(settings, with), gop(settings, with));
            let mut out: [Vec<Encoded>; 2] = Default::default();
            for n in 0..9 {
                let at = |x: usize, y: usize| 40 + ((x + 3 * n) * (y + n) / 7 % 160) as u16;
                let plane = |w: usize, h: usize| -> Vec<u16> {
                    (0..w * h).map(|i| at(i % w, i / w)).collect()
                };
                let tall = height as usize;
                let (y, c) = (&plane(w, tall), plane(half, tall.div_ceil(2)));
                let (u, v) = (&c, &c.iter().map(|&s| 255 - s).collect::<Vec<_>>());
                let picture = Picture { y, u, v };
                out[0].extend(own.push(&picture).unwrap());
                let planes = [held(y, w, 9), held(u, half, 0), held(v, half, 31)];
                out[1].extend(shared.push_shared(Arc::new(Held(planes))).unwrap());
            }
            out[0].extend(own.flush().unwrap());
            out[1].extend(shared.flush().unwrap());
            assert_eq!(out[0].len(), 9);
            assert!(out[0] == out[1], "{width}x{height} {with:?}");
        }
    }
}

#[test]
fn pictures_that_lack_samples_are_refused() {
    let fine = || {
        [
            (vec![9; 64 * 64], 64),
            (vec![9; 32 * 32], 32),
            (vec![9; 32 * 32], 32),
        ]
    };
    let push = |bits, planes| {
        let mut gop = gop(settings(64, 64, bits), (2, 1));
        gop.push_shared(Arc::new(Held(planes))).is_ok()
    };
    assert!(push(8, fine()));
    assert!(!push(10, fine()), "bytes for samples of 10 bits");
    for plane in 0..3 {
        let mut short = fine();
        short[plane].0.pop();
        assert!(!push(8, short), "a sample less in plane {plane}");
        let mut narrow = fine();
        narrow[plane].1 -= 1;
        assert!(!push(8, narrow), "rows that overlap in plane {plane}");
        let mut none = fine();
        none[plane] = (Vec::new(), 0);
        assert!(!push(8, none), "no plane {plane}");
    }
}
