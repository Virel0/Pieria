//! Packs any bitmaps for the composite shader, picture after picture: any places (past every
//! edge too), sizes (up to u32::MAX across and down, with pixels that don't hold them), opacities and picture sizes, pixels shared between bitmaps and kept from one
//! picture to the next or dropped, under small limits. Nothing panics; what the shader is given
//! stays inside its buffers (every record's pixels inside the atlas, every list's entries naming
//! a record); and an atlas kept up to date by the uploads alone holds, at each record's place,
//! that bitmap's own pixels, so nothing stale or overwritten is ever drawn.
//!
//! The processor lays the same bitmaps over a picture: it refuses the pixels the packing does, leaves
//! every sample no bitmap reaches alone, and makes the same picture whatever it was given before.

#![no_main]

use std::sync::Arc;

use libfuzzer_sys::fuzz_target;
use pieria_core::Limits;
use pieria_gpu::picture::burn::{Atlas, Bitmap, Burned, Coding, MAX_BITMAPS, Packed, RECORD_WORDS};
use pieria_gpu::picture::{Colour, Layout, Matrix, Siting, Transfer};

const LIMITS: Limits = Limits {
    max_allocation: 1 << 20,
    max_elements: 1 << 16,
    max_depth: 32,
};

struct Input<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Input<'_> {
    fn byte(&mut self) -> u8 {
        let b = self.bytes.get(self.at).copied().unwrap_or(0);
        self.at += 1;
        b
    }

    fn more(&self) -> bool {
        self.at < self.bytes.len()
    }

    fn small(&mut self) -> u32 {
        u32::from(u16::from_le_bytes([self.byte(), self.byte()]) % 700)
    }
}

/// Pixels of `width` x `height`, every byte its place plus `seed`, so each bitmap's differ.
fn pixels(width: u32, height: u32, seed: u8) -> Arc<[u8]> {
    (0..width * height * 4)
        .map(|i| (i as u8).wrapping_add(seed))
        .collect::<Vec<u8>>()
        .into()
}

/// Checks `packed` against `bitmaps` and the atlas as the uploads left it.
fn check(packed: &Packed, bitmaps: &[Bitmap], size: [u32; 2], atlas: &mut Vec<u8>) {
    let capacity = packed.capacity as usize * 4;
    if packed.fresh || atlas.len() != capacity {
        atlas.clear();
        atlas.resize(capacity, 0);
    }
    let mut uploaded: Vec<(u64, u64)> = Vec::new();
    for u in &packed.uploads {
        let b = &bitmaps[u.bitmap];
        let at = u.at as usize * 4;
        atlas[at..at + b.pixels.len()].copy_from_slice(&b.pixels);
        uploaded.push((u.at, u.at + u64::from(b.width) * u64::from(b.height)));
    }
    uploaded.sort_unstable();
    assert!(uploaded.windows(2).all(|w| w[0].1 <= w[1].0), "uploads overlap");
    let count = packed.count as usize;
    assert!(count > 0 && count <= MAX_BITMAPS);
    // The records, in order, are the bitmaps that show.
    let shown: Vec<&Bitmap> = bitmaps.iter().filter(|b| shows(b, size)).collect();
    assert_eq!(shown.len(), count);
    for (record, b) in packed.words.chunks(RECORD_WORDS).take(count).zip(&shown) {
        let [x, y, w, h, first, stride, alpha, _] = record.try_into().unwrap();
        assert!(w > 0 && h > 0 && x + w <= size[0] && y + h <= size[1]);
        assert_eq!((stride, alpha), (b.width, u32::from(b.alpha)));
        let (skip_x, skip_y) = (x as i64 - i64::from(b.x), y as i64 - i64::from(b.y));
        for row in 0..h as usize {
            let at = (first as usize + row * stride as usize) * 4;
            let theirs = ((skip_y as usize + row) * b.width as usize + skip_x as usize) * 4;
            let length = w as usize * 4;
            assert_eq!(atlas[at..at + length], b.pixels[theirs..theirs + length], "stale");
        }
    }
    let [starts, entries] = packed.lists.map(|v| v as usize);
    let tiles = (packed.tiles[0] * packed.tiles[1]) as usize;
    let list = &packed.words[starts..=starts + tiles];
    assert!(list.windows(2).all(|w| w[0] <= w[1]) && list[0] == 0);
    assert_eq!(packed.words.len(), entries + list[tiles] as usize);
    assert!(packed.words[entries..].iter().all(|&n| (n as usize) < count));
}

/// Whether some of `b` is inside a picture of `size` and it isn't faded out.
fn shows(b: &Bitmap, size: [u32; 2]) -> bool {
    let inside = |origin: i32, length: u32, side: u32| {
        i64::from(origin).max(0) < (i64::from(origin) + i64::from(length)).min(i64::from(side))
    };
    b.alpha > 0 && inside(b.x, b.width, size[0]) && inside(b.y, b.height, size[1])
}

/// What the processor lays bitmaps over pictures of `size` with, HDR or not.
fn processor(size: [u32; 2], choice: u8) -> Burned {
    let output = Layout {
        size,
        bit_depth: 8,
        full_range: choice & 1 != 0,
        siting: Siting::Left,
    };
    let coding = Coding {
        matrix: [Matrix::Bt601, Matrix::Bt709][usize::from(choice >> 1 & 1)],
        full_range: choice & 4 != 0,
    };
    let hdr = [None, None, Some(Transfer::Pq), Some(Transfer::Hlg)][usize::from(choice >> 3 & 3)];
    Burned::new(&output, Colour::Keep, coding, hdr).unwrap()
}

/// Lays `bitmaps` over a picture with `kept`, which laid others before, and checks it.
fn lay(kept: &mut Burned, fresh: &mut Burned, bitmaps: &[Bitmap], size: [u32; 2]) -> bool {
    let [w, h] = size.map(|s| s as usize);
    let before: Vec<u8> = (0..w * h + 2 * w.div_ceil(2) * h.div_ceil(2))
        .map(|i| (i * 7) as u8)
        .collect();
    let [mut one, mut other] = [before.clone(), before.clone()];
    let laid = kept.burn(&mut one, bitmaps.to_vec()).is_ok();
    assert_eq!(fresh.burn(&mut other, bitmaps.to_vec()).is_ok(), laid);
    assert!(one == other, "what was laid before shows");
    let reached = |x: i64, y: i64| {
        bitmaps.iter().any(|b| {
            let (left, top) = (i64::from(b.x), i64::from(b.y));
            let (right, end) = (left + i64::from(b.width), top + i64::from(b.height));
            b.alpha > 0 && (left..right).contains(&x) && (top..end).contains(&y)
        })
    };
    // Looking at every sample would take most of the time.
    for at in (0..w * h).step_by(97) {
        assert!(!laid || one[at] == before[at] || reached((at % w) as i64, (at / w) as i64));
    }
    laid
}

fuzz_target!(|data: &[u8]| {
    let mut input = Input { bytes: data, at: 0 };
    let mut packer = Atlas::new(&LIMITS);
    let mut mirror = Vec::new();
    let mut kept: Option<(Burned, ([u32; 2], u8))> = None;
    // Pixels kept between pictures, as a renderer keeps an event's picture while it shows.
    let mut pool: Vec<(u32, u32, Arc<[u8]>)> = Vec::new();
    for picture in 0..8u8 {
        if !input.more() {
            break;
        }
        let size = [1 + input.small(), 1 + input.small()];
        let count = usize::from(input.byte() % 12);
        let mut bitmaps = Vec::new();
        for n in 0..count {
            let choice = input.byte();
            let (width, height, shared) = match pool.get(usize::from(choice % 8)) {
                Some(kept) if choice & 0x80 != 0 => kept.clone(),
                // Any width and height, up to u32::MAX, over a few pixels that can't hold them.
                _ if choice & 0x40 != 0 => {
                    let mut wide = || u32::from_le_bytes([input.byte(), input.byte(), input.byte(), input.byte()]);
                    (wide(), wide(), pixels(1, 1, picture))
                }
                _ => {
                    let (w, h) = (input.small() % 300, input.small() % 200);
                    let made = (w, h, pixels(w, h, picture.wrapping_mul(16) ^ n as u8));
                    pool.push(made.clone());
                    made
                }
            };
            let x = i32::from(input.byte() as i8) * 8;
            let y = i32::from(input.byte() as i8) * 4;
            bitmaps.push(Bitmap {
                x,
                y,
                width,
                height,
                pixels: shared,
                alpha: input.byte(),
            });
        }
        if input.byte() % 4 == 0 {
            pool.clear();
        }
        // Half of the pictures are of the size of the last one, as a video's are.
        let choice = input.byte();
        if kept.is_none() || choice & 0x80 != 0 {
            kept = Some((processor(size, choice), (size, choice)));
        }
        if let Some((burned, (last, choice))) = kept.as_mut() {
            let (size, choice) = (*last, *choice);
            let laid = lay(burned, &mut processor(size, choice), &bitmaps, size);
            let whole = |b: &Bitmap| {
                let pixels = u64::from(b.width).checked_mul(u64::from(b.height));
                pixels.and_then(|p| p.checked_mul(4)) == Some(b.pixels.len() as u64)
            };
            assert_eq!(laid, bitmaps.iter().all(whole));
            // The same ones once more, and none.
            assert!(!laid || lay(burned, &mut processor(size, choice), &bitmaps, size));
            assert!(lay(burned, &mut processor(size, choice), &[], size));
        }
        match packer.pack(&bitmaps, size) {
            Ok(Some(packed)) => check(&packed, &bitmaps, size, &mut mirror),
            Ok(None) => assert!(!bitmaps.iter().any(|b| shows(b, size))),
            Err(_) => {}
        }
    }
});
