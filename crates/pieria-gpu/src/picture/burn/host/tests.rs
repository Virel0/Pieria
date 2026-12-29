use std::sync::Arc;

use super::super::reference::composite_onto;
use super::*;
use crate::picture::reference::{largest_difference, noise, unpack};
use crate::picture::{Matrix, Siting};

fn layout(size: [u32; 2]) -> Layout {
    Layout {
        size,
        bit_depth: 8,
        full_range: false,
        siting: Siting::Left,
    }
}

const TV_601: Coding = Coding {
    matrix: Matrix::Bt601,
    full_range: false,
};

/// Some bitmaps of any colours and alphas over a picture of `size`, some past its edges, some
/// clear.
fn bitmaps(size: [u32; 2], mut seed: u32) -> Vec<Bitmap> {
    let mut below = |n: u32| {
        seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
        (seed >> 16) % n
    };
    let mut made = Vec::new();
    for _ in 0..5 {
        let [width, height] = [below(size[0]) + 1, below(size[1]) + 1];
        let mut pixels = Vec::new();
        for at in 0..width * height {
            let alpha = match at / 7 % 4 {
                0 => 0,
                1 => 255,
                _ => below(256),
            };
            pixels.extend([(); 3].map(|()| below(alpha + 1) as u8));
            pixels.push(alpha as u8);
        }
        made.push(Bitmap {
            x: below(2 * size[0]) as i32 - size[0] as i32 / 2,
            y: below(2 * size[1]) as i32 - size[1] as i32 / 2,
            width,
            height,
            pixels: pixels.into(),
            alpha: [255, 255, 90, 0][below(4) as usize],
        });
    }
    made
}

fn burned(size: [u32; 2], hdr: Option<Transfer>) -> Burned {
    Burned::new(&layout(size), Colour::Keep, TV_601, hdr).unwrap()
}

#[test]
fn bitmaps_are_laid_over_as_the_shader_does() {
    let (mut apart, mut all) = (0, 0);
    for hdr in [None, Some(Transfer::Pq), Some(Transfer::Hlg)] {
        for (n, size) in [[48, 32], [47, 31], [1, 1], [130, 6], [2, 9]]
            .into_iter()
            .enumerate()
        {
            let layout = layout(size);
            let mut burned = burned(size, hdr);
            for seed in 0..12 {
                let bitmaps = bitmaps(size, seed + 100 * n as u32);
                // The second picture they stay on is another one.
                for picture in [noise(&layout, seed), noise(&layout, seed + 50)] {
                    let exact = composite_onto(&layout, TV_601, hdr, &picture, &bitmaps);
                    let mut made = picture;
                    burned.burn(&mut made, bitmaps.clone()).unwrap();
                    let most = largest_difference(&layout, &exact, &made);
                    assert!(
                        most.iter().all(|&by| by <= 1),
                        "{hdr:?} {size:?} {seed}: {most:?}"
                    );
                    apart += exact.iter().zip(&made).filter(|(a, b)| a != b).count();
                    all += exact.len();
                }
            }
        }
    }
    println!("{apart} of {all}");
}

#[test]
fn bitmaps_are_laid_over_ten_bits_as_the_shader_does() {
    for hdr in [None, Some(Transfer::Pq), Some(Transfer::Hlg)] {
        for size in [[48, 32], [47, 31], [130, 6]] {
            let layout = Layout {
                bit_depth: 10,
                ..layout(size)
            };
            let mut burned = Burned::deep(&layout, TV_601, hdr).unwrap();
            for seed in 0..12 {
                let bitmaps = bitmaps(size, seed);
                let mut made = noise(&layout, seed);
                let exact = composite_onto(&layout, TV_601, hdr, &made, &bitmaps);
                burned.burn(&mut made, bitmaps).unwrap();
                let most = largest_difference(&layout, &exact, &made);
                assert!(
                    most.iter().all(|&by| by <= 1),
                    "{hdr:?} {size:?} {seed}: {most:?}"
                );
            }
        }
    }
    assert!(Burned::deep(&layout([4, 4]), TV_601, None).is_err());
}

#[test]
fn only_what_bitmaps_reach_is_worked_out_and_kept_while_they_stay() {
    let size = [64, 48];
    let text = |x, y, alpha: u8| Bitmap {
        x,
        y,
        width: 8,
        height: 4,
        // Its first column and its last row are clear.
        pixels: (0..32u32)
            .flat_map(|at| match at % 8 == 0 || at >= 24 {
                true => [0; 4],
                false => [255; 4],
            })
            .collect(),
        alpha,
    };
    let mut burned = burned(size, None);
    let mut picture = vec![50; 64 * 48 * 3 / 2];
    let shown = vec![text(9, 2, 255), text(31, 40, 128)];
    burned.burn(&mut picture, shown.clone()).unwrap();
    let rows: Vec<_> = burned
        .reached
        .iter()
        .map(|r| (r.y, r.pairs.clone()))
        .collect();
    assert_eq!(rows, [(1, 5..9), (2, 5..9), (20, 16..20), (21, 16..20)]);
    let planes = unpack(&layout(size), &picture);
    assert_eq!((planes[0][2 * 64 + 9], planes[0][2 * 64 + 10]), (50, 235));
    assert_eq!(planes[0][41 * 64 + 32], 143);

    // The same ones again, from other memory, change nothing in what's kept.
    let kept = burned.over.added.as_ptr();
    let again = shown.iter().map(|b| Bitmap {
        pixels: Arc::from(&*b.pixels),
        ..b.clone()
    });
    burned.burn(&mut picture, again.collect()).unwrap();
    assert_eq!(
        (burned.over.added.as_ptr(), burned.reached.len()),
        (kept, 4)
    );
    // None at all leave the picture as it is, and so do those after ones that were refused.
    let before = picture.clone();
    burned.burn(&mut picture, Vec::new()).unwrap();
    assert_eq!(picture, before);
    let short = Bitmap {
        height: 5,
        ..text(0, 0, 255)
    };
    assert!(
        burned
            .burn(&mut picture, vec![text(0, 0, 255), short])
            .is_err()
    );
    burned.burn(&mut picture, Vec::new()).unwrap();
    assert_eq!(picture, before);
}

#[test]
fn what_the_shader_or_the_processor_doesnt_take_is_refused() {
    let matrix = Colour::Matrix {
        from: Matrix::Bt2020,
        to: Matrix::Bt709,
    };
    let hdr = Some(Transfer::Pq);
    let new = |output: &Layout, colour, hdr| Burned::new(output, colour, TV_601, hdr);
    assert!(new(&layout([4, 4]), matrix, None).is_ok());
    assert!(new(&layout([4, 4]), matrix, hdr).is_err());
    let ten = Layout {
        bit_depth: 10,
        ..layout([4, 4])
    };
    assert!(new(&ten, Colour::Keep, None).is_err());
    let mut burned = burned([4, 4], None);
    assert!(burned.burn(&mut [0; 23], Vec::new()).is_err());
    let one = bitmaps([4, 4], 1).remove(0);
    let one = Bitmap {
        x: 0,
        y: 0,
        alpha: 9,
        ..one
    };
    let many = vec![one; super::super::MAX_BITMAPS + 1];
    assert!(burned.burn(&mut [0; 24], many).is_err());
}
