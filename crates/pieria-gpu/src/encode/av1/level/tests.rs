use super::*;

/// The level for frames of `w` x `h` at `fps`, `peak` bit/s or a constant quantizer (none).
fn at(w: u32, h: u32, fps: u32, peak: Option<u64>, max: u32) -> Option<u8> {
    level([w, h], [fps, 1], peak, max).ok().map(|l| l.idc)
}

#[test]
fn levels_follow_annex_a_under_rate_control() {
    assert_eq!(at(352, 288, 25, Some(1_000_000), 23), Some(0), "2.0");
    assert_eq!(at(1280, 720, 30, Some(1_000_000), 23), Some(5), "3.1");
    assert_eq!(at(1920, 1080, 30, Some(1_000_000), 23), Some(8), "4.0");
    assert_eq!(at(1920, 1080, 60, Some(1_000_000), 23), Some(9), "4.1");
    assert_eq!(at(3840, 2160, 30, Some(1_000_000), 23), Some(12), "5.0");
    assert_eq!(at(3840, 2160, 60, Some(1_000_000), 23), Some(13), "5.1");
    // 25 Mbit/s at 1080p30 is past 4.0's 12 and 4.1's 20: 5.0's 30.
    assert_eq!(at(1920, 1080, 30, Some(25_000_000), 23), Some(12));
    // A width past 4.0's 6,144 though its picture size fits.
    assert_eq!(at(6400, 300, 30, Some(1_000_000), 23), Some(12));
    assert_eq!(
        at(3840, 2160, 30, Some(1_000_000), 9),
        None,
        "past the device's"
    );
    assert_eq!(
        at(16_385, 16, 30, Some(1_000_000), 23),
        None,
        "wider than any level"
    );
    assert_eq!(
        at(352, 288, 25, Some(200_000_000), 23),
        None,
        "past every MainMbps"
    );
}

#[test]
fn a_constant_quantizer_claims_the_level_its_frames_could_need() {
    // At 352 x 288 and 25 frames a second, annex A lets a level 2.0 stream take 33.2 Mbit/s
    // (1,328,128 bits a frame) and every level from 2.1 up 47.5 Mbit/s: 5.2 is the first whose
    // 60 Mbit/s holds that. A peak of 0 for constant QP had claimed 2.0.
    let samples = 352 * 288;
    assert_eq!(worst_case(samples, [25, 1], &LEVELS[0]), 1_328_128);
    assert_eq!(worst_case(samples, [25, 1], &LEVELS[13]), 1_901_824);
    assert_eq!(at(352, 288, 25, None, 23), Some(14));
    // At 1080p30 no level's MainMbps holds 1.17 Gbit/s: the highest level that holds the rest,
    // within the device's.
    assert_eq!(at(1920, 1080, 30, None, 23), Some(19));
    assert_eq!(at(1920, 1080, 30, None, 12), Some(12));
    assert_eq!(
        at(16_385, 16, 30, None, 23),
        None,
        "no level holds the picture"
    );
}

#[test]
fn takes_rates_whose_products_pass_64_bits() {
    // A denominator of 4,250,000,000 times a level's 4.7 billion samples a second is more than
    // a u64 holds; every product is worked in 128 bits.
    let slow = level([3840, 2160], [1, 4_250_000_000], Some(150_000_000), 23);
    assert_eq!(slow.map(|l| l.idc).ok(), Some(18), "6.2's 160 Mbit/s");
    let wide = level([3840, 2160], [u32::MAX, u32::MAX], None, 23);
    assert!(wide.is_ok());
}
