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
fn a_constant_quantizer_claims_the_level_of_its_size_and_rate() {
    // As NVENC's AV1 writes under constant QP on the same GPU
    // (`docs/decisions/vulkan-av1-encode.md`): 2.0, 4.0 and 5.1. Counting the most bits annex A
    // lets such frames take had claimed 5.2 and 6.3 for the first two, past what many hardware
    // decoders take.
    assert_eq!(at(352, 288, 25, None, 23), Some(0), "2.0");
    assert_eq!(at(1920, 1080, 30, None, 23), Some(8), "4.0");
    assert_eq!(at(3840, 2160, 60, None, 23), Some(13), "5.1");
    assert_eq!(at(3840, 2160, 60, None, 12), None, "past the device's");
    assert_eq!(
        at(16_385, 16, 30, None, 23),
        None,
        "no level holds the picture"
    );
}

#[test]
fn the_default_bitrate_keeps_the_level_of_the_size_and_rate() {
    // A quarter of the size's and rate's level's MainMbps, whose VBR peak of twice that the
    // level holds: 1080p30 at 3 Mbit/s claims 4.0 (12 Mbit/s), no higher than 5.1.
    for (size, rate, bitrate, idc) in [
        ([352, 288], [25, 1], 375_000, 0),
        ([1280, 720], [30, 1], 2_500_000, 5),
        ([1920, 1080], [30, 1], 3_000_000, 8),
        ([1920, 1080], [60, 1], 5_000_000, 9),
        ([3840, 2160], [60, 1], 10_000_000, 13),
    ] {
        assert_eq!(default_bitrate(size, rate), bitrate, "{size:?} at {rate:?}");
        let peak = Some(2 * bitrate);
        assert_eq!(at(size[0], size[1], rate[0], peak, 23), Some(idc));
        assert_eq!(
            at(size[0], size[1], rate[0], None, 23),
            Some(idc),
            "the size's and rate's own"
        );
    }
    // Past every level: the highest's, which the plan then refuses.
    assert_eq!(default_bitrate([16_385, 16], [30, 1]), 40_000_000);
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
