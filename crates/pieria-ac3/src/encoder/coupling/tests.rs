use super::coordinates::factor;
use super::*;

/// Coordinates come back within the mantissa's rounding: under 1/64 of the value over its
/// smallest, 0.5, so 3.2 %.
#[test]
fn coordinates_round_trip() {
    let mut v = 0.02f32;
    while v < 7.75 {
        let c = quantize(&[v; SUB_BANDS], 1);
        let back = factor(&c, 0);
        assert!((back - v).abs() <= 0.032 * v, "{v} came back as {back}");
        v *= 1.07;
    }
    // Bands share the master, which the largest sets; the smallest keep what precision is left.
    let mut values = [0f32; SUB_BANDS];
    values[..3].copy_from_slice(&[0.003, 0.4, 0.01]);
    let c = quantize(&values, 3);
    assert_eq!(c.master, 1);
    for (band, &v) in values.iter().enumerate().take(3) {
        assert!((factor(&c, band) - v).abs() <= 0.032 * v, "{band}");
    }
}

/// Nothing gives zero, and values past what the codes reach give the most they do.
#[test]
fn coordinates_at_the_ends() {
    let mut values = [0f32; SUB_BANDS];
    values[1] = 1e9;
    let c = quantize(&values, 2);
    assert_eq!(factor(&c, 0), 0.0);
    assert_eq!(factor(&c, 1), 7.75);
    // A value far below the master's reach takes exponent 15's smaller steps.
    values[1] = 7.0;
    values[2] = 1e-4;
    let c = quantize(&values, 3);
    assert_eq!(c.codes[2].0, 15);
    assert!((factor(&c, 2) - 1e-4).abs() < 0.1e-4);
}

/// Table E.1.12's bands: from sub-band 8, the bands ffmpeg's encoder was seen to use at 192
/// kbit/s, 8, 9 to 11 and 12 to 14.
#[test]
fn bands_follow_the_structure() {
    let range = Range { begin: 8, end: 15 };
    let bands: Vec<_> = range.bands().collect();
    assert_eq!(bands, [(133, 145), (145, 181), (181, 217)]);
    assert_eq!(range.band_count(), 3);
    assert!(!range.joins(0) && !range.joins(1) && range.joins(2));
    let low = Range { begin: 2, end: 5 };
    assert_eq!(
        low.bands().collect::<Vec<_>>(),
        [(61, 73), (73, 85), (85, 97)]
    );
}

/// Coupling ends with the channels' bandwidth, rounded up to a sub-band.
#[test]
fn coupling_ends_with_the_bandwidth() {
    assert_eq!(end_for(196), 14);
    assert_eq!(end_for(181), 12);
    assert_eq!(end_for(253), 18);
    assert_eq!(Coupling::new(Some(end_for(73))).end, Some(3));
    // Nothing above the lowest beginning: no coupling.
    assert_eq!(Coupling::new(Some(2)).end, None);
}
