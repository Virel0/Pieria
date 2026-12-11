use std::sync::Arc;

use pieria_core::Limits;

use super::*;

fn bitmap(x: i32, y: i32, width: u32, height: u32) -> Bitmap {
    let pixels: Arc<[u8]> = vec![255u8; (width * height * 4) as usize].into();
    Bitmap {
        x,
        y,
        width,
        height,
        pixels,
        alpha: 255,
    }
}

/// Each record's words: x, y, width, height, first pixel, row length, opacity.
fn records(packed: &Packed) -> Vec<[u32; 7]> {
    packed.words[..packed.count as usize * RECORD_WORDS]
        .chunks(RECORD_WORDS)
        .map(|r| [r[0], r[1], r[2], r[3], r[4], r[5], r[6]])
        .collect()
}

/// The bitmaps each tile's list names, tile by tile across then down.
fn tile_lists(packed: &Packed) -> Vec<Vec<u32>> {
    let [starts, entries] = packed.lists.map(|v| v as usize);
    let tiles = (packed.tiles[0] * packed.tiles[1]) as usize;
    (0..tiles)
        .map(|t| {
            let (a, b) = (packed.words[starts + t], packed.words[starts + t + 1]);
            packed.words[entries + a as usize..entries + b as usize].to_vec()
        })
        .collect()
}

#[test]
fn uploads_a_bitmap_once_while_it_shows() {
    let mut atlas = Atlas::new(&Limits::default());
    let a = bitmap(10, 20, 30, 4);
    let first = atlas
        .pack(std::slice::from_ref(&a), [64, 64])
        .unwrap()
        .unwrap();
    assert_eq!(first.uploads, [Upload { bitmap: 0, at: 0 }]);
    assert!(first.fresh);
    let again = Bitmap {
        alpha: 100,
        ..a.clone()
    };
    let second = atlas.pack(&[again], [64, 64]).unwrap().unwrap();
    assert!(second.uploads.is_empty(), "the atlas holds it");
    assert!(!second.fresh);
    assert_eq!(records(&second), [[10, 20, 30, 4, 0, 30, 100]]);
}

#[test]
fn a_bitmap_gone_leaves_its_place_to_the_next() {
    let mut atlas = Atlas::new(&Limits::default());
    let (a, b) = (bitmap(0, 0, 8, 8), bitmap(0, 10, 8, 8));
    atlas.pack(&[a, b.clone()], [64, 64]).unwrap();
    // `a` went; `c`, its size, takes its place, and `b` stays where it was.
    let c = bitmap(20, 0, 8, 8);
    let packed = atlas.pack(&[b, c], [64, 64]).unwrap().unwrap();
    assert_eq!(packed.uploads, [Upload { bitmap: 1, at: 0 }]);
    assert_eq!(records(&packed)[0][4], 64);
    assert_eq!(records(&packed)[1][4], 0);
}

#[test]
fn shared_pixels_are_uploaded_once() {
    let mut atlas = Atlas::new(&Limits::default());
    let a = bitmap(0, 0, 4, 4);
    let b = Bitmap { x: 30, ..a.clone() };
    let packed = atlas.pack(&[a, b], [64, 64]).unwrap().unwrap();
    assert_eq!(packed.uploads.len(), 1);
    assert_eq!(packed.count, 2);
    assert_eq!(records(&packed)[1][4], records(&packed)[0][4]);
}

#[test]
fn grows_the_atlas_and_packs_it_afresh_when_it_is_full() {
    let mut atlas = Atlas::new(&Limits::default());
    let small = bitmap(0, 0, 16, 16);
    let packed = atlas
        .pack(std::slice::from_ref(&small), [1024, 1024])
        .unwrap()
        .unwrap();
    assert_eq!(packed.capacity, 1 << 16, "the least an atlas is made for");
    // Larger than the atlas: everything shown is uploaded again into a larger one.
    let large = bitmap(0, 100, 1024, 100);
    let packed = atlas.pack(&[small, large], [1024, 1024]).unwrap().unwrap();
    assert!(packed.fresh);
    assert_eq!(packed.capacity, 1 << 17);
    assert_eq!(packed.uploads.len(), 2);
    let ends: Vec<u64> = packed.uploads.iter().map(|u| u.at).collect();
    assert_eq!(ends, [0, 256]);
}

#[test]
fn clips_bitmaps_to_the_picture() {
    let mut atlas = Atlas::new(&Limits::default());
    let partly = bitmap(-3, 60, 10, 10);
    let outside = bitmap(100, 0, 4, 4);
    let packed = atlas.pack(&[partly, outside], [64, 64]).unwrap().unwrap();
    // Columns 3 to 9 and rows 0 to 3 of the first; the second not at all, nor uploaded.
    assert_eq!(records(&packed), [[0, 60, 7, 4, 3, 10, 255]]);
    assert_eq!(packed.uploads.len(), 1);
    let none = atlas.pack(&[bitmap(64, 64, 4, 4)], [64, 64]).unwrap();
    assert!(none.is_none());
}

#[test]
fn lists_the_bitmaps_reaching_each_tile_in_order() {
    let mut atlas = Atlas::new(&Limits::default());
    let shown = [
        bitmap(20, 20, 30, 5),
        bitmap(0, 18, 17, 40),
        bitmap(47, 40, 1, 1),
    ];
    let packed = atlas.pack(&shown, [100, 100]).unwrap().unwrap();
    assert_eq!(packed.first_tile, [0, 1]);
    assert_eq!(packed.tiles, [4, 3]);
    let lists = tile_lists(&packed);
    for (t, list) in lists.iter().enumerate() {
        let (tx, ty) = (t as u32 % 4, 1 + t as u32 / 4);
        let expected: Vec<u32> = shown
            .iter()
            .enumerate()
            .filter(|(_, b)| {
                let (x0, y0) = (b.x as u32, b.y as u32);
                let (x1, y1) = (x0 + b.width - 1, y0 + b.height - 1);
                x0 / TILE <= tx && tx <= x1 / TILE && y0 / TILE <= ty && ty <= y1 / TILE
            })
            .map(|(n, _)| n as u32)
            .collect();
        assert_eq!(list, &expected, "tile {tx},{ty}");
    }
}

#[test]
fn refuses_bitmaps_whose_pixels_dont_match_their_size() {
    let mut atlas = Atlas::new(&Limits::default());
    let short = Bitmap {
        width: 5,
        ..bitmap(0, 0, 4, 4)
    };
    assert!(atlas.pack(&[short], [64, 64]).is_err());
}

#[test]
fn refuses_bitmaps_past_the_limits() {
    let limits = Limits {
        max_allocation: 1 << 12,
        ..Limits::default()
    };
    let mut atlas = Atlas::new(&limits);
    // 32x32 pixels take 4,096 bytes; two of them pass the limit.
    assert!(atlas.pack(&[bitmap(0, 0, 16, 16)], [64, 64]).is_ok());
    let both = [bitmap(0, 0, 32, 32), bitmap(0, 32, 32, 32)];
    assert!(matches!(
        atlas.pack(&both, [64, 64]),
        Err(DecodeError::Limit(_))
    ));
    let many = vec![bitmap(0, 0, 1, 1); MAX_BITMAPS + 1];
    let mut atlas = Atlas::new(&Limits::default());
    assert!(atlas.pack(&many, [64, 64]).is_err());
}

#[test]
fn forgets_every_bitmap_after_a_refusal() {
    let limits = Limits {
        max_elements: 4,
        ..Limits::default()
    };
    let mut atlas = Atlas::new(&limits);
    let kept = bitmap(0, 0, 4, 4);
    atlas.pack(std::slice::from_ref(&kept), [64, 64]).unwrap();
    // Reaching more tiles than the limit allows is refused after the new bitmap was placed;
    // its upload won't happen, so the next picture uploads everything again.
    let wide = bitmap(0, 0, 64, 64);
    assert!(atlas.pack(&[kept.clone(), wide], [64, 64]).is_err());
    let again = atlas.pack(&[kept], [64, 64]).unwrap().unwrap();
    assert_eq!(again.uploads.len(), 1);
}

#[test]
fn refuses_a_size_whose_bytes_overflow() {
    let mut atlas = Atlas::new(&Limits::default());
    let huge = Bitmap {
        width: u32::MAX,
        height: u32::MAX,
        ..bitmap(0, 0, 1, 1)
    };
    assert!(matches!(
        atlas.pack(&[huge], [64, 64]),
        Err(DecodeError::Unsupported(_))
    ));
}
