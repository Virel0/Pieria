use pieria_core::{Limits, Threads};

use crate::coarse::Coarse;
use crate::encoder::{Encoded, Encoder, Previous};
use crate::{Gop, Picture, Preset, Settings, Spacing, Tiling, Tools};

/// `count` pictures of `w` × `h` at `depth` bits: a texture that moves a little each
/// picture over a dark half that hardly changes, with a square that appears from nowhere.
fn pictures(w: usize, h: usize, depth: u8, count: usize) -> Vec<[Vec<u16>; 3]> {
    let max = (1u32 << depth) - 1;
    let mut state = 77u32;
    let mut noise = move || {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        state >> 29
    };
    let mut plane = |w: usize, h: usize, t: usize, scale: usize| -> Vec<u16> {
        let mut out = Vec::with_capacity(w * h);
        for y in 0..h {
            for x in 0..w {
                let (sx, sy) = (x * scale + 3 * t, y * scale + t);
                let texture = ((sx * sx / 7 + sy * 13 + (sx ^ sy) * 5) % 200) as u32;
                let dark = 12 + ((x * scale + y * scale / 3) % 9) as u32;
                let fresh =
                    t > 1 && (40..72).contains(&(x * scale)) && (30..60).contains(&(y * scale));
                let v = match (fresh, x * scale * 2 < w * scale) {
                    (true, _) => 180 + ((x * 31 + y * 17 + t * 5) % 60) as u32,
                    (false, true) => texture + 20,
                    (false, false) => dark,
                };
                out.push(((v + noise()) << (depth - 8)).min(max) as u16);
            }
        }
        out
    };
    (0..count)
        .map(|t| {
            let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
            [
                plane(w, h, t, 1),
                plane(cw, ch, t, 2),
                plane(cw, ch, t + 9, 2),
            ]
        })
        .collect()
}

/// The pictures coded with the frames after the first as inter frames of the flow that
/// works in samples of 16 bits, each predicting from the one before.
fn plain(encoder: &Encoder, pictures: &[[Vec<u16>; 3]]) -> Vec<Encoded> {
    let settings = encoder.settings();
    let shown = (settings.width as usize, settings.height as usize);
    let mut out = Vec::new();
    let mut before = None;
    for [y, u, v] in pictures {
        let picture = Picture { y, u, v };
        let coarse = before
            .as_ref()
            .map(|(_, planes): &(_, [crate::plane::Plane; 3])| {
                Coarse::of(&planes[0], shown, settings.bit_depth)
            });
        let previous = before.as_ref().map(|(cdfs, planes)| Previous {
            reference: encoder
                .reference(planes)
                .unwrap()
                .with_coarse(coarse.as_ref().unwrap()),
            cdfs: encoder.carries_cdfs().then_some(cdfs),
        });
        let (encoded, cdfs, planes) = encoder
            .encode_at(&picture, previous, settings.quantizer)
            .unwrap();
        out.push(encoded);
        before = Some((cdfs, planes));
    }
    out
}

#[test]
fn frames_in_planes_of_their_own_samples_are_those_of_the_flow_in_16_bits() {
    let carry = Tiling {
        spacing: Spacing::Uniform {
            columns_log2: 1,
            rows_log2: 1,
        },
        groups: 1,
        carry_cdfs: true,
    };
    let cases = [
        (
            200,
            136,
            8,
            100,
            Tools {
                deblock: true,
                cdef: true,
                restoration: false,
            },
            3,
            Some(carry.clone()),
        ),
        (136, 72, 10, 120, Tools::NONE, 1, None),
        (
            131,
            77,
            8,
            60,
            Tools {
                deblock: true,
                cdef: false,
                restoration: false,
            },
            2,
            None,
        ),
        (
            264,
            200,
            10,
            90,
            Tools {
                deblock: true,
                cdef: true,
                restoration: false,
            },
            4,
            Some(carry.clone()),
        ),
    ];
    for (w, h, depth, quantizer, tools, threads, tiling) in cases {
        let settings = Settings {
            width: w,
            height: h,
            bit_depth: depth,
            quantizer,
        };
        let tiling = tiling.unwrap_or_default();
        let pictures = pictures(w as usize, h as usize, depth, 5);
        let encoder = Encoder::tiled(settings, &tiling, &Limits::default())
            .unwrap()
            .with_tools(tools)
            .with_threads(Threads::new(threads))
            .with_preset(Preset::LIVE)
            .with_reconstruction();
        assert!(encoder.lean());
        let want = plain(&encoder, &pictures);
        let mut gop = Gop::tiled(settings, 100, &tiling, &Limits::default())
            .unwrap()
            .with_tools(tools)
            .with_threads(Threads::new(threads))
            .with_preset(Preset::LIVE)
            .with_reconstruction();
        let mut coded = 0;
        for (n, ([y, u, v], want)) in pictures.iter().zip(&want).enumerate() {
            let got = gop.encode(&Picture { y, u, v }).unwrap();
            assert!(
                got.data == want.data,
                "{w} × {h} at {depth} bits: picture {n}"
            );
            assert!(
                got.reconstruction == want.reconstruction,
                "picture {n}'s samples"
            );
            coded += got.data.len();
        }
        // Blocks with residuals, and not a stream of nothing.
        assert!(coded > 5 * 200, "{coded} bytes");
    }
}
