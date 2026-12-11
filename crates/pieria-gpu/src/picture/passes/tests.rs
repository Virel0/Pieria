use pieria_core::Limits;

use super::*;
use crate::picture::{Layout, Light, SDR_WHITE, Siting, Tiling, Transfer};

fn settings(from: [u32; 2], to: [u32; 2], colour: Colour, filter: Filter) -> Settings {
    let layout = |size, siting| Layout {
        size,
        bit_depth: 10,
        full_range: false,
        siting,
    };
    Settings {
        input: layout(from, Siting::TopLeft),
        output: layout(to, Siting::Left),
        filter,
        colour,
    }
}

fn pq() -> Colour {
    Colour::ToneMap {
        transfer: Transfer::Pq,
        light: Light::default(),
        target: SDR_WHITE,
    }
}

/// Every source row (first and last, within the picture) `picture.comp` reads for output chroma
/// row `b`, luma rows then chroma rows, worked out row by row without the margin.
fn read_by(s: &Settings, b: u32) -> [[i64; 2]; 2] {
    let [src_h, dst_h] = [s.input.size[1], s.output.size[1]].map(f64::from);
    let ratio = src_h / dst_h;
    let stretch = ratio.max(1.0);
    let in_y = f64::from(s.input.siting.offset()[1]);
    let out_y = f64::from(s.output.siting.offset()[1]);
    let colour = !matches!(s.colour, Colour::Keep);
    let mut luma = vec![];
    let mut chroma = vec![];
    for y in [2 * b, 2 * b + 1]
        .into_iter()
        .filter(|&y| y < s.output.size[1])
    {
        let p = (f64::from(y) + 0.5) * ratio - 0.5;
        luma.push(reach(s.filter, p, stretch));
        if colour {
            chroma.push(reach(s.filter, (p - in_y) / 2.0, (ratio * 0.5).max(1.0)));
        }
    }
    let at = (f64::from(2 * b) + out_y + 0.5) * ratio - 0.5;
    chroma.push(reach(s.filter, (at - in_y) / 2.0, stretch));
    if colour {
        luma.push(reach(s.filter, at, (ratio * 2.0).max(1.0)));
    }
    let within = |spans: Vec<[i64; 2]>, count: u32| {
        let end = i64::from(count) - 1;
        let first = spans.iter().map(|s| s[0]).min().unwrap().clamp(0, end);
        let last = spans.iter().map(|s| s[1]).max().unwrap().clamp(0, end);
        [first, last]
    };
    [
        within(luma, s.input.size[1]),
        within(chroma, s.input.chroma_size()[1]),
    ]
}

/// Checks that `passes` covers every output chroma row once, in order, and that each band
/// filters every source row its output rows read.
fn check(s: &Settings, passes: &Passes) {
    let mut next = 0;
    for band in &passes.bands {
        assert_eq!(band.blocks[0], next, "{s:?}: bands follow each other");
        assert!(band.blocks[1] > 0);
        next += band.blocks[1];
        let has = |rows: [u32; 2], [first, last]: [i64; 2]| {
            i64::from(rows[0]) <= first && last < i64::from(rows[0] + rows[1])
        };
        for b in band.blocks[0]..band.blocks[0] + band.blocks[1] {
            let [luma, chroma] = read_by(s, b);
            assert!(
                has(band.luma_rows, luma),
                "{s:?}: {band:?} row {b}: {luma:?}"
            );
            assert!(
                has(band.chroma_rows, chroma),
                "{s:?}: {band:?} row {b}: {chroma:?}"
            );
        }
        assert!(band.luma_rows[0] + band.luma_rows[1] <= s.input.size[1]);
        assert!(band.chroma_rows[0] + band.chroma_rows[1] <= s.input.chroma_size()[1]);
    }
    assert_eq!(next, s.output.chroma_size()[1], "{s:?}: every row");
    assert!(
        passes.regions.iter().all(|r| r % 4 == 0),
        "vec4 reads line up"
    );
    assert!(passes.regions.is_sorted());
}

#[test]
fn takes_a_1080p_picture_in_one_band() {
    let s = settings([1920, 1080], [1280, 720], pq(), Filter::Bicubic);
    let passes = s.passes();
    check(&s, &passes);
    assert_eq!(passes.bands.len(), 1);
    let band = passes.bands[0];
    assert_eq!(band.luma_rows, [0, 1080]);
    assert_eq!(band.chroma_rows, [0, 540]);
    assert_eq!(band.blocks, [0, 360]);
    // Luma rows hold 1,280 + 640 floats, chroma rows 1,280 + 2,560.
    let regions = [
        0,
        1080 * 1280,
        1080 * 1280 + 540 * 2560,
        1080 * 1280 + 540 * 3840,
    ];
    assert_eq!(passes.regions, regions);
    assert_eq!(passes.mid_bytes, 4 * (1080 * 1920 + 540 * 3840));
}

#[test]
fn splits_4k_into_bands_that_fit() {
    for (to, colour, filter) in [
        ([1920, 1080], pq(), Filter::Bicubic),
        ([1920, 1080], Colour::Keep, Filter::Bilinear),
        ([480, 270], pq(), Filter::Bicubic),
        ([7680, 4320], pq(), Filter::Bicubic),
    ] {
        let s = settings([3840, 2160], to, colour, filter);
        let passes = s.passes();
        check(&s, &passes);
        assert!(
            passes.mid_bytes <= MID_TARGET,
            "{s:?}: {}",
            passes.mid_bytes
        );
    }
    let s = settings([3840, 2160], [1920, 1080], pq(), Filter::Bicubic);
    assert_eq!(s.passes().bands.len(), 2, "about 50 MB in one");
}

#[test]
fn keeps_no_regions_for_colours_kept() {
    let s = settings([1920, 1080], [1280, 720], Colour::Keep, Filter::Bicubic);
    let passes = s.passes();
    check(&s, &passes);
    let [lh, cl, cc, lc] = passes.regions;
    assert_eq!([lh, cl], [0, 1080 * 1280]);
    assert_eq!(cl, cc, "no chroma at luma columns");
    assert_eq!(
        lc,
        cc + 540 * 1280,
        "nothing after chroma at chroma columns"
    );
    assert_eq!(passes.mid_bytes, 4 * u64::from(lc));
}

#[test]
fn covers_odd_and_tiny_pictures() {
    for (from, to) in [
        ([1, 1], [5, 3]),
        ([33, 7], [100, 21]),
        ([64, 48], [17, 13]),
        ([65, 33], [33, 17]),
        ([801, 601], [101, 76]),
        ([2, 2], [1, 1]),
    ] {
        for filter in [Filter::Bilinear, Filter::Bicubic] {
            for colour in [Colour::Keep, pq()] {
                let s = settings(from, to, colour, filter);
                check(&s, &s.passes());
            }
        }
    }
}

#[test]
fn keeps_the_largest_pictures_within_every_device() {
    let big = Limits {
        max_allocation: 1 << 31,
        ..Limits::default()
    };
    let side = crate::picture::MAX_SIDE;
    for (from, to) in [
        ([side, side], [side, side]),
        ([side, side], [side / 8, side / 8]),
        ([side / 8, side / 8], [side, side]),
    ] {
        let s = settings(from, to, pq(), Filter::Bicubic);
        let plan = s.plan(&big).unwrap();
        assert!(plan.passes.mid_bytes <= MID_TARGET, "{from:?} to {to:?}");
        check(&s, &plan.passes);
    }
}

#[test]
fn pushes_the_band_after_the_sizes() {
    let s = settings([3840, 2160], [1920, 1080], pq(), Filter::Bicubic);
    let plan = s.plan(&Limits::default()).unwrap();
    let band = plan.passes.bands[1];
    let push = plan.band_push(&band);
    assert_eq!(push.len(), crate::picture::PUSH_BYTES as usize);
    assert_eq!(push[..32], plan.push[..]);
    assert_eq!(push[32..36], plan.passes.regions[0].to_ne_bytes());
    assert_eq!(push[64..68], band.blocks[0].to_ne_bytes());
    let down = band.blocks[1];
    assert_eq!(
        plan.band_groups(&band, Tiling::Square),
        [120, down.div_ceil(8)]
    );
    assert_eq!(
        plan.band_groups(&band, Tiling::Rows),
        [30, down.div_ceil(2)]
    );
    let down = band.luma_rows[1].div_ceil(4) + band.chroma_rows[1].div_ceil(4);
    assert_eq!(
        plan.across_groups(&band),
        [15, down],
        "960 chroma columns, 64 a group"
    );
}
