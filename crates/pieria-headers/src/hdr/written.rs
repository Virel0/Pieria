//! AV1's metadata OBUs as written, read back.

use super::*;
use crate::av1::obus;

/// What `light` reads back as once written, and how many OBUs it took.
fn back(light: &HdrLight) -> (HdrLight, usize) {
    let written = av1_light_obus(light);
    let read = obus(&written).unwrap();
    let mut all = HdrLight::default();
    for obu in &read {
        let own = av1_light(obu.obu_type, obu.payload);
        all.mastering = all.mastering.or(own.mastering);
        all.content = all.content.or(own.content);
    }
    (all, read.len())
}

#[test]
fn light_written_for_av1_reads_back() {
    let content = Some(ContentLight {
        max_cll: 1000,
        max_fall: 400,
    });
    // Rec. 2020's and P3's primaries, and displays of 1,000 and 4,000 cd/m2.
    for (primaries, max_luminance, min_luminance) in [
        (
            [[35_400, 14_600], [8_500, 39_850], [6_550, 2_300]],
            10_000_000,
            1,
        ),
        (
            [[34_000, 16_000], [13_250, 34_500], [7_500, 3_000]],
            40_000_000,
            50,
        ),
    ] {
        let mastering = Some(Mastering {
            primaries,
            white: [15_635, 16_450],
            max_luminance,
            min_luminance,
        });
        for (mastering, content, count) in [
            (mastering, content, 2),
            (mastering, None, 1),
            (None, content, 1),
            (None, None, 0),
        ] {
            let light = HdrLight {
                mastering,
                content,
                hdr10_plus: false,
            };
            assert_eq!(back(&light), (light, count));
        }
    }
}

#[test]
fn values_past_av1s_are_its_greatest() {
    let light = HdrLight {
        mastering: Some(Mastering {
            primaries: [[u16::MAX; 2]; 3],
            white: [50_000, 0],
            max_luminance: u64::MAX,
            min_luminance: u64::MAX,
        }),
        ..HdrLight::default()
    };
    let (read, _) = back(&light);
    let read = read.mastering.unwrap();
    assert_eq!((read.primaries[0], read.white), ([49_999; 2], [49_999, 0]));
    assert_eq!(read.max_luminance, u64::from(u32::MAX) * 10_000 / 256);
}
