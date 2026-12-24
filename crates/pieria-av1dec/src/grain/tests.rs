use pieria_core::Limits;
use pieria_headers::av1::FilmGrain;

use super::*;

fn grain_with(change: impl FnOnce(&mut FilmGrain)) -> FilmGrain {
    let mut p = FilmGrain::NONE;
    p.apply_grain = true;
    p.grain_seed = 1234;
    p.update_grain = true;
    change(&mut p);
    p
}

fn picture(bits: u32, value: u16) -> Picture {
    let mut picture = Picture::new(70, 38, bits, false, &Limits::default()).unwrap();
    for plane in &mut picture.planes {
        plane.data.fill(value);
    }
    picture
}

#[test]
fn the_random_register_shifts_in_the_feedback_bit() {
    // From 1: the feedback is bit 0, so the register becomes 0x8000, then shifts down.
    let mut random = Random(1);
    assert_eq!(random.next(8), 0x80);
    assert_eq!(random.next(8), 0x40);
    assert_eq!(random.next(11), 0x100);
    // Bits 1, 3 and 12 feed back as bit 0 does.
    assert_eq!(Random(0b10).next(1), 1);
    assert_eq!(Random(0b1000).next(1), 1);
    assert_eq!(Random(1 << 12).next(1), 1);
    assert_eq!(Random(0b11).next(1), 0);
}

#[test]
fn the_scaling_function_joins_its_points_with_lines() {
    assert_eq!(scaling_lut(&[], &[], 0), [0; 256]);
    assert_eq!(scaling_lut(&[100], &[40], 1), [40; 256]);
    let lut = scaling_lut(&[50, 150], &[10, 110], 2);
    assert_eq!((lut[0], lut[49], lut[50]), (10, 10, 10));
    assert_eq!((lut[75], lut[100], lut[125]), (35, 60, 85));
    assert_eq!((lut[150], lut[255]), (110, 110));
}

#[test]
fn ten_bit_samples_read_between_the_entries() {
    let lut = scaling_lut(&[0, 255], &[0, 255], 2);
    assert_eq!(scale(&lut, 77, 8), 77);
    // 402 is half way from entry 100 to entry 101.
    assert_eq!(scale(&lut, 400, 10), 100);
    assert_eq!(scale(&lut, 402, 10), 101);
    assert_eq!(scale(&lut, 1023, 10), 255);
}

#[test]
fn grain_without_points_changes_nothing() {
    let p = grain_with(|_| {});
    let mut out = picture(8, 100);
    apply(&p, &mut out, false, &Limits::default()).unwrap();
    assert_eq!(out, picture(8, 100));
}

#[test]
fn luma_points_grain_the_luma_and_leave_the_chroma() {
    let p = grain_with(|p| {
        p.num_y_points = 1;
        (p.point_y_value[0], p.point_y_scaling[0]) = (0, 80);
        p.grain_scaling_minus_8 = 2;
    });
    let (mut a, mut b) = (picture(8, 100), picture(8, 100));
    apply(&p, &mut a, false, &Limits::default()).unwrap();
    apply(&p, &mut b, false, &Limits::default()).unwrap();
    // The same seed gives the same grain.
    assert_eq!(a, b);
    let plain = picture(8, 100);
    assert_ne!(a.planes[0].row(0, 5, 70), plain.planes[0].row(0, 5, 70));
    assert_eq!(a.planes[1], plain.planes[1]);
    // It is noise about the picture: its mean stays near.
    let mean = |plane: &crate::plane::Plane| {
        let sum: u64 = (0..38)
            .flat_map(|y| plane.row(0, y, 70))
            .map(|&s| u64::from(s))
            .sum();
        sum / (70 * 38)
    };
    assert!(
        (98..=102).contains(&mean(&a.planes[0])),
        "{}",
        mean(&a.planes[0])
    );
    // Another seed, another grain.
    let other = FilmGrain {
        grain_seed: 4321,
        ..p
    };
    apply(&other, &mut b, false, &Limits::default()).unwrap();
    assert_ne!(a.planes[0].row(0, 5, 70), b.planes[0].row(0, 5, 70));
}

#[test]
fn chroma_scaled_from_luma_takes_grain_without_points_of_its_own() {
    let p = grain_with(|p| {
        p.num_y_points = 1;
        (p.point_y_value[0], p.point_y_scaling[0]) = (0, 120);
        p.chroma_scaling_from_luma = true;
    });
    let mut out = picture(10, 400);
    apply(&p, &mut out, false, &Limits::default()).unwrap();
    assert_ne!(
        out.planes[1].row(0, 3, 35),
        picture(10, 400).planes[1].row(0, 3, 35)
    );
    assert_ne!(out.planes[1].row(0, 3, 35), out.planes[2].row(0, 3, 35));
}

#[test]
fn the_restricted_range_holds_the_grained_samples() {
    let p = grain_with(|p| {
        p.num_y_points = 1;
        (p.point_y_value[0], p.point_y_scaling[0]) = (0, 255);
        p.clip_to_restricted_range = true;
    });
    let mut out = picture(8, 17);
    apply(&p, &mut out, false, &Limits::default()).unwrap();
    let luma: Vec<u16> = (0..38)
        .flat_map(|y| out.planes[0].row(0, y, 70).to_vec())
        .collect();
    assert!(luma.iter().all(|&s| (16..=235).contains(&s)));
    assert!(luma.contains(&16));
}

#[test]
fn the_grain_template_keeps_to_the_sample_range() {
    let p = grain_with(|p| {
        p.num_y_points = 1;
        p.ar_coeff_lag = 3;
        p.ar_coeffs_y_plus_128 = [160; 24];
        p.ar_coeff_shift_minus_6 = 0;
    });
    let depth = Depth::new(8);
    let grain = generate(&p, depth, false);
    assert_eq!(grain.luma.len(), 82 * 73);
    assert_eq!(grain.cb.len(), 44 * 38);
    assert!(
        grain
            .luma
            .iter()
            .all(|&g| (depth.min..=depth.max).contains(&g))
    );
    // No luma points: no luma grain is drawn, and monochrome has no chroma grain.
    let none = generate(&grain_with(|_| {}), depth, true);
    assert!(none.luma.iter().all(|&g| g == 0) && none.cb.is_empty());
}
