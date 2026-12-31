use std::iter;
use std::sync::Arc;

use pieria_h264enc::Shared;
use pieria_headers::av1::Stream;

use super::*;

/// The size of pictures split into tiles.
const TILES: [u32; 2] = [960, 540];

/// How a picture's samples lie.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Lies {
    Pairs,
    Planes,
    Shared,
}

/// A picture lent by a decoder: its planes, each line a few samples longer than the picture's.
#[derive(Debug)]
struct Lent([(Vec<u8>, usize); 3]);

impl Shared for Lent {
    fn plane(&self, plane: usize) -> (&[u8], usize) {
        let (samples, stride) = &self.0[plane];
        (samples, *stride)
    }
}

/// The `n`th picture of `size`: waves that move on, chroma's planes unlike each other.
fn picture(n: usize, [width, height]: [u32; 2], depth: u8, lies: Lies) -> Decoded {
    let [w, h] = [width as usize, height as usize];
    let plane = |w: usize, h: usize, by: usize| -> Vec<u8> {
        (0..w * h)
            .map(|i| ((i % w * by + 3 * n) % 160 + (i / w + n) % 32) as u8 + 20)
            .collect()
    };
    let half = [w.div_ceil(2), h.div_ceil(2)];
    let [y, u, v] = [
        plane(w, h, 3),
        plane(half[0], half[1], 1),
        plane(half[0], half[1], 2),
    ];
    let mut data = y.clone();
    match lies {
        Lies::Pairs => data.extend(u.iter().zip(&v).flat_map(|(u, v)| [*u, *v])),
        _ => data.extend(u.iter().chain(&v)),
    }
    if depth == 10 {
        data = data
            .iter()
            .flat_map(|&s| (u16::from(s) << 8).to_le_bytes())
            .collect();
    }
    let shared = (lies == Lies::Shared).then(|| {
        let long = |plane: &[u8], w: usize| {
            let lines = plane.chunks(w).flat_map(|line| [line, &[7; 5]].concat());
            (lines.collect(), w + 5)
        };
        data.clear();
        Arc::new(Lent([long(&y, w), long(&u, half[0]), long(&v, half[0])])) as Arc<dyn Shared>
    });
    Decoded {
        data,
        chroma: match lies {
            Lies::Pairs => Chroma::Pairs,
            _ => Chroma::Planes,
        },
        shared,
        lent: None,
        size: [width, height],
        depth,
        ns: 0,
        segment: 0,
    }
}

fn shape(size: [u32; 2], depth: u8) -> Shape {
    Shape {
        aspect: None,
        size,
        depth,
        frame_rate: [24, 1],
        gop: 150,
    }
}

/// Eight pictures coded on `threads`, the fifth a key one besides the first.
fn coded(size: [u32; 2], depth: u8, lies: Lies, threads: usize) -> Vec<Vec<u8>> {
    let rate = Asked::Bits([900_000, 1_800_000, 1_800_000]);
    let settings = Settings::new(&shape(size, depth), &rate).unwrap();
    let mut encoder = settings
        .open(Threads::new(threads), &Limits::default())
        .unwrap();
    let mut out = Vec::new();
    for n in 0..8 {
        let key = n % 4 == 0;
        let back = encoder.push(picture(n, size, depth, lies), key).unwrap();
        // A lent picture's buffer isn't the pool's.
        assert_eq!(back.is_some(), lies != Lies::Shared);
        out.extend(iter::from_fn(|| encoder.take()));
    }
    // Pictures of a group come out after it, the last ones once the encoder is told to end.
    encoder.finish().unwrap();
    out.extend(iter::from_fn(|| encoder.take()));
    assert_eq!(out.len(), 8);
    let coded = out.into_iter().enumerate().map(|(n, coded)| {
        assert_eq!((coded.number, coded.key), (n as u64, n % 4 == 0));
        coded.data
    });
    coded.collect()
}

#[test]
fn every_thread_count_gives_the_same_bytes() {
    for (size, depth) in [([176, 144], 8), ([87, 71], 10), (TILES, 8)] {
        let one = coded(size, depth, Lies::Pairs, 1);
        for threads in [2, 5, 12] {
            let several = coded(size, depth, Lies::Pairs, threads);
            assert!(one == several, "{size:?} on {threads}");
        }
    }
}

#[test]
fn a_picture_codes_the_same_however_its_samples_lie() {
    for size in [[176, 144], [87, 71]] {
        for depth in [8, 10] {
            let pairs = coded(size, depth, Lies::Pairs, 2);
            assert!(pairs == coded(size, depth, Lies::Planes, 2), "{size:?}");
            // Decoders lend pictures of 8 bits alone.
            if depth == 8 {
                assert!(pairs == coded(size, depth, Lies::Shared, 2), "{size:?}");
            }
        }
    }
}

#[test]
fn large_pictures_are_split_into_tiles() {
    for (size, tiles) in [([176, 144], 1), ([848, 480], 1), (TILES, 4)] {
        let units = coded(size, 8, Lies::Pairs, 3);
        let mut reader = Stream::new();
        let read = reader.temporal_unit(&units[0], &Limits::default()).unwrap();
        let info = &read[0].header.tile_info;
        let count = info.tile_cols * info.tile_rows;
        assert_eq!(count, tiles, "{size:?}");
    }
}

#[test]
fn a_picture_of_another_size_is_an_error() {
    let rate = Asked::Quantiser(120);
    let settings = Settings::new(&shape([176, 144], 8), &rate).unwrap();
    for lies in [Lies::Pairs, Lies::Planes, Lies::Shared] {
        let mut encoder = settings.open(Threads::ONE, &Limits::default()).unwrap();
        let small = picture(0, [88, 72], 8, lies);
        assert!(encoder.push(small, true).is_err(), "{lies:?}");
        let mut none = picture(0, [176, 144], 8, Lies::Planes);
        none.data.clear();
        assert!(encoder.push(none, true).is_err());
    }
}

#[test]
fn a_level_is_claimed_for_the_rate_as_well_as_the_size() {
    let level = |size, bits: u64| {
        let rate = Asked::Bits([bits, 2 * bits, 2 * bits]);
        Settings::new(&shape(size, 8), &rate).map(|s| s.level)
    };
    // Level 4.0 for 1080 lines at 24 pictures a second, up to 12 Mbit/s; 5.0 up to 30.
    assert_eq!(level([1920, 1080], 5_000_000).unwrap(), 8);
    assert!(level([1920, 1080], 14_000_000).unwrap() > 8);
    assert_eq!(level([1920, 1080], 2_000_000_000).unwrap_err().code, 4);
    // A size past every level's is said to have none.
    assert_eq!(level([20_000, 200], 1_000_000).unwrap(), NO_LEVEL);
    let refused = Settings::new(&shape([176, 144], 8), &Asked::Quantiser(0));
    assert_eq!(refused.unwrap_err().code, 4);
}
