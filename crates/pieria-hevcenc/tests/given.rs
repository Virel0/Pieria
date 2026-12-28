//! The ways a picture comes to the encoder: in turns or in planes, packed or where something else
//! holds it, all make the same stream.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

mod common;

use common::{encoded, joined, moving};
use pieria_core::{Error, Limits, Threads};
use pieria_hevcenc::{Chroma, Encoder, Rate, Settings, Shared, encode};

const SIZE: [usize; 2] = [70, 50];

fn settings(depth: u8) -> Settings {
    Settings {
        width: SIZE[0] as u32,
        height: SIZE[1] as u32,
        bit_depth: depth,
        frame_rate: (25, 1),
        rate: Rate::Quantiser(30),
        between: 3,
        reconstruction: false,
        sample_aspect_ratio: None,
    }
}

/// The stream of the pictures of `raw`, each given by `push`.
fn stream(
    depth: u8,
    raw: &[Vec<u8>],
    push: impl Fn(&mut Encoder<'_>, &[u8]) -> Result<(), Error>,
) -> Vec<u8> {
    let limits = Limits::default();
    encode(settings(depth), Threads::new(2), &limits, |encoder| {
        raw.iter().try_for_each(|picture| push(encoder, picture))?;
        encoder.finish()?;
        let coded = std::iter::from_fn(|| encoder.take());
        Ok(coded.flat_map(|c| c.data).collect())
    })
    .unwrap()
}

/// `picture`, whose samples take `bytes` each, with all of Cb and then all of Cr.
fn planar(picture: &[u8], bytes: usize) -> Vec<u8> {
    let (luma, chroma) = picture.split_at(SIZE[0] * SIZE[1] * bytes);
    let of = |channel: usize| chroma.chunks(bytes).skip(channel).step_by(2).flatten();
    luma.iter().chain(of(0)).chain(of(1)).copied().collect()
}

/// Planes whose lines have three samples more than the picture's, but for the last.
#[derive(Debug)]
struct Padded([(Vec<u8>, usize); 3]);

impl Padded {
    fn new(planar: &[u8]) -> Self {
        let [w, h] = SIZE;
        let (luma, chroma) = planar.split_at(w * h);
        let (cb, cr) = chroma.split_at(chroma.len() / 2);
        Self([(luma, w), (cb, w / 2), (cr, w / 2)].map(|(plane, wide)| {
            let mut lines: Vec<u8> = plane
                .chunks(wide)
                .flat_map(|line| [line, &[99; 3]].concat())
                .collect();
            lines.truncate(lines.len() - 3);
            (lines, wide + 3)
        }))
    }
}

impl Shared for Padded {
    fn plane(&self, plane: usize) -> (&[u8], usize) {
        (&self.0[plane].0, self.0[plane].1)
    }
}

#[test]
fn pictures_given_any_way_make_the_same_stream() {
    for depth in [8u8, 10] {
        let bytes = usize::from(depth.div_ceil(8));
        let raw = moving("parts", SIZE.map(|n| n as u32), depth, 6);
        let want = joined(&encoded(settings(depth), 0, 2, &raw).unwrap()).0;
        let pictures: Vec<Vec<u8>> = raw
            .chunks(SIZE[0] * SIZE[1] * bytes * 3 / 2)
            .map(<[u8]>::to_vec)
            .collect();
        let planes: Vec<Vec<u8>> = pictures.iter().map(|p| planar(p, bytes)).collect();
        let pairs = stream(depth, &pictures, |e, p| {
            e.push_packed(p, Chroma::Pairs, false)
        });
        assert!(pairs == want, "{depth} bits in turns");
        let apart = stream(depth, &planes, |e, p| {
            e.push_packed(p, Chroma::Planes, false)
        });
        assert!(apart == want, "{depth} bits in planes");
        if depth == 8 {
            let shared = stream(depth, &planes, |e, p| e.push_shared(&Padded::new(p), false));
            assert!(shared == want, "shared");
        }
    }
}

#[test]
fn pictures_of_another_size_are_refused_any_way() {
    let picture = planar(&moving("still", SIZE.map(|n| n as u32), 8, 1), 1);
    let limits = Limits::default();
    let refused = |r: Result<(), Error>| matches!(r, Err(Error::Invalid { .. }));
    encode(settings(8), Threads::ONE, &limits, |encoder| {
        for chroma in [Chroma::Pairs, Chroma::Planes] {
            for wrong in [&picture[1..], &[&picture[..], &[0]].concat(), &[]] {
                assert!(refused(encoder.push_packed(wrong, chroma, false)));
            }
        }
        for plane in 0..3 {
            let mut short = Padded::new(&picture);
            short.0[plane].0.pop();
            assert!(refused(encoder.push_shared(&short, false)));
            let mut narrow = Padded::new(&picture);
            narrow.0[plane].1 = SIZE[0] / 2 - 1;
            assert!(refused(encoder.push_shared(&narrow, false)));
        }
        Ok(())
    })
    .unwrap();
    // One held elsewhere is of 8 bits.
    encode(settings(10), Threads::ONE, &limits, |encoder| {
        assert!(refused(encoder.push_shared(&Padded::new(&picture), false)));
        Ok(())
    })
    .unwrap();
}
