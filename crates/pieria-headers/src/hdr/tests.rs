use super::*;

/// x265's `--master-display` for a P3 display of 1,000 to 0.0001 cd/m2: G(13250,34500)
/// B(7500,3000) R(34000,16000) WP(15635,16450) L(10000000,1).
const P3: [u8; 24] = [
    0x33, 0xC2, 0x86, 0xC4, 0x1D, 0x4C, 0x0B, 0xB8, 0x84, 0xD0, 0x3E, 0x80, 0x3D, 0x13, 0x40, 0x42,
    0x00, 0x98, 0x96, 0x80, 0x00, 0x00, 0x00, 0x01,
];

fn p3() -> Mastering {
    Mastering {
        primaries: [[13250, 34500], [7500, 3000], [34000, 16000]],
        white: [15635, 16450],
        max_luminance: 10_000_000,
        min_luminance: 1,
    }
}

#[test]
fn reads_both_sei_messages() {
    let mut payload = vec![137, 24];
    payload.extend(P3);
    payload.extend([144, 4, 0x03, 0xE8, 0x01, 0x90, 0x80]);
    let light = sei_light(&payload);
    assert_eq!(light.mastering, Some(p3()));
    assert_eq!(
        light.content,
        Some(ContentLight {
            max_cll: 1000,
            max_fall: 400
        })
    );
}

#[test]
fn takes_emulation_prevention_out_and_skips_other_messages() {
    // A user data message of 300 bytes (255 + 45), then a content light level of 0, 3 coded
    // with an emulation prevention byte: 00 00 03 03.
    let mut payload = vec![5, 0xFF, 45];
    payload.extend([0x11; 300]);
    payload.extend([144, 4, 0x00, 0x00, 0x03, 0x00, 0x03, 0x80]);
    let light = sei_light(&payload);
    assert_eq!(light.mastering, None);
    assert_eq!(
        light.content,
        Some(ContentLight {
            max_cll: 0,
            max_fall: 3
        })
    );
}

#[test]
fn leaves_out_messages_cut_short() {
    let mut payload = vec![137, 24];
    payload.extend(&P3[..20]);
    assert_eq!(
        sei_light(&payload),
        HdrLight::default(),
        "the message runs past"
    );
    let mut short = vec![137, 20];
    short.extend(&P3[..20]);
    short.push(0x80);
    assert_eq!(
        sei_light(&short),
        HdrLight::default(),
        "too short for its syntax"
    );
    assert_eq!(sei_light(&[0xFF; 9]), HdrLight::default());
    assert_eq!(sei_light(&[]), HdrLight::default());
}

#[test]
fn reads_av1s_metadata_in_its_own_units() {
    // R, G, B and white in 0.16 fixed point, then 1,000 cd/m2 in 24.8 and 0.005 in 18.14.
    let mut mdcv = vec![HDR_MDCV as u8];
    mdcv.extend(&P3[..16]);
    mdcv.extend((1000u32 * 256).to_be_bytes());
    mdcv.extend(82u32.to_be_bytes());
    mdcv.push(0x80);
    let light = av1_light(5, &mdcv);
    let m = light.mastering.unwrap();
    assert_eq!(m.max_luminance, 10_000_000);
    assert_eq!(m.min_luminance, 50, "82 / 16384 cd/m2, rounded down");
    let cll = av1_light(5, &[HDR_CLL as u8, 0x02, 0x58, 0x00, 0xC8, 0x80]);
    assert_eq!(
        cll.content,
        Some(ContentLight {
            max_cll: 600,
            max_fall: 200
        })
    );
    assert_eq!(
        av1_light(6, &mdcv),
        HdrLight::default(),
        "not a metadata OBU"
    );
    assert_eq!(
        av1_light(5, &[4, 1, 2]),
        HdrLight::default(),
        "another type"
    );
    assert_eq!(av1_light(5, &[HDR_CLL as u8, 1]), HdrLight::default());
}

#[test]
fn turns_av1s_chromaticities_into_sei_steps() {
    // BT.2020's red, 0.708 0.292, and D65, 0.3127 0.3290, in AV1's 0.16 fixed point.
    let fixed = |v: f64| ((v * 65_536.0).round() as u16).to_be_bytes();
    let mut mdcv = vec![HDR_MDCV as u8];
    for v in [0.708, 0.292, 0.170, 0.797, 0.131, 0.046, 0.3127, 0.3290] {
        mdcv.extend(fixed(v));
    }
    mdcv.extend((1000u32 * 256).to_be_bytes());
    mdcv.extend(82u32.to_be_bytes());
    let m = av1_light(5, &mdcv).mastering.unwrap();
    assert_eq!(m.primaries[0], [35_400, 14_600]);
    assert_eq!(m.white, [15_635, 16_450]);
}

/// An HDR10+ ITU-T T.35 message's first bytes, then made-up metadata.
const T35: [u8; 10] = [0xB5, 0x00, 0x3C, 0x00, 0x01, 0x04, 0x01, 0x40, 0x00, 0x0C];

#[test]
fn tells_hdr10_plus_by_its_t35_header() {
    assert!(is_hdr10_plus(&T35));
    // Any application version.
    let mut version = T35;
    version[6] = 0;
    assert!(is_hdr10_plus(&version));
    // Another country, provider, provider oriented code or application.
    for at in [0, 2, 4, 5] {
        let mut other = T35;
        other[at] ^= 1;
        assert!(!is_hdr10_plus(&other), "byte {at}");
    }
    assert!(!is_hdr10_plus(&T35[..6]), "no application version");
}

#[test]
fn finds_hdr10_plus_in_sei_messages_and_metadata_obus() {
    // An SEI payload of type 4 holding the message, after a content light level.
    let mut sei = vec![144, 4, 0x03, 0xE8, 0x01, 0x90, 4, T35.len() as u8];
    sei.extend(T35);
    sei.push(0x80);
    let light = sei_light(&sei);
    assert!(light.hdr10_plus);
    assert_eq!(light.content.map(|c| c.max_cll), Some(1000));
    // Another T.35 message, ATSC's captions, isn't HDR10+.
    assert!(!sei_light(&[4, 4, 0xB5, 0x00, 0x31, 0x47, 0x80]).hdr10_plus);
    // AV1's METADATA_TYPE_ITUT_T35.
    let mut obu = vec![4];
    obu.extend(T35);
    obu.push(0x80);
    assert!(av1_light(5, &obu).hdr10_plus);
    assert!(!av1_light(6, &obu).hdr10_plus, "not a metadata OBU");
}

#[test]
fn reads_mp4s_boxes() {
    let content = Some(ContentLight {
        max_cll: 400,
        max_fall: 100,
    });
    let mdcv = mp4_light(*b"mdcv", &P3);
    assert_eq!(mdcv.mastering, Some(p3()));
    assert_eq!(
        mp4_light(*b"clli", &[0x01, 0x90, 0x00, 0x64]).content,
        content
    );
    // The same display in `SmDm`, which ffprobe reads as red 44564/65536 and 20972/65536,
    // green, blue, white, a peak of 256000/256 and a black of 82/16384.
    let mut smdm = vec![0, 0, 0, 0];
    for v in [44564u16, 20972, 17367, 45220, 9830, 3932, 20493, 21561] {
        smdm.extend(v.to_be_bytes());
    }
    smdm.extend(256_000u32.to_be_bytes());
    smdm.extend(82u32.to_be_bytes());
    let coll = [0, 0, 0, 0, 0x01, 0x90, 0x00, 0x64];
    let light = mp4_light(*b"SmDm", &smdm);
    assert_eq!(
        light.mastering,
        Some(Mastering {
            primaries: [[34000, 16000], [13250, 34500], [7500, 3000]],
            white: [15635, 16450],
            max_luminance: 10_000_000,
            min_luminance: 50,
        })
    );
    assert_eq!(mp4_light(*b"CoLL", &coll).content, content);
    // Cut short, of another version, or another atom: nothing.
    let whole: [(&[u8; 4], &[u8]); 4] = [
        (b"mdcv", &P3),
        (b"clli", &coll[4..]),
        (b"SmDm", &smdm),
        (b"CoLL", &coll),
    ];
    for (kind, body) in whole {
        for len in 0..body.len() {
            assert_eq!(
                mp4_light(*kind, &body[..len]),
                HdrLight::default(),
                "{kind:?} of {len}"
            );
        }
    }
    smdm[0] = 1;
    assert_eq!(mp4_light(*b"SmDm", &smdm), HdrLight::default());
    assert_eq!(
        mp4_light(*b"CoLL", &[1, 0, 0, 0, 1, 144, 0, 100]),
        HdrLight::default()
    );
    assert_eq!(mp4_light(*b"colr", &P3), HdrLight::default());
}
