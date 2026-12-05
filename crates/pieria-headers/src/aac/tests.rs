//! The bytes here are taken from the files observed (`docs/observations/aac-setup-data.md`).

use super::*;

fn hex(s: &str) -> Vec<u8> {
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
        .collect()
}

fn config(s: &str) -> AacConfig {
    parse_audio_specific_config(&hex(s)).unwrap()
}

#[test]
fn reads_ffmpegs_lc_configs() {
    // Mono at 48 kHz, with the SBR extension saying there's no SBR.
    let c = config("118856e500");
    assert_eq!(
        (c.object_type, c.sample_rate, c.channel_configuration),
        (2, 48_000, 1)
    );
    assert_eq!(
        (c.channels, c.sbr_sample_rate, c.ps),
        (Some(1), None, false)
    );
    // 7.1 is configuration 12.
    let c = config("11e056e500");
    assert_eq!((c.channel_configuration, c.channels), (12, Some(8)));
    // 2.1: configuration 0, and a program configuration follows.
    let c = config("118004c4010020000c4c61766336332e312e31303256e500");
    assert_eq!(
        (c.channel_configuration, c.channels, c.sbr_sample_rate),
        (0, None, None)
    );
    // Every rate index, as the observed files at each rate gave them.
    for (i, &rate) in SAMPLE_RATES.iter().enumerate() {
        let i = u8::try_from(i).unwrap();
        let bytes = [0x10 | (i >> 1), (i << 7) | 0x08];
        assert_eq!(
            parse_audio_specific_config(&bytes).unwrap().sample_rate,
            rate
        );
    }
}

#[test]
fn reads_apples_he_aac_and_he_aac_v2() {
    // HE-AAC: a 24 kHz stereo core, SBR to 48 kHz.
    let c = config("131056e598");
    assert_eq!(
        (c.object_type, c.sample_rate, c.channels),
        (2, 24_000, Some(2))
    );
    assert_eq!((c.sbr_sample_rate, c.ps), (Some(48_000), false));
    // HE-AACv2: a mono core, SBR to 48 kHz, and parametric stereo.
    let c = config("130856e59d4880");
    assert_eq!(
        (c.channels, c.sbr_sample_rate, c.ps),
        (Some(1), Some(48_000), true)
    );
}

#[test]
fn reads_apples_ld_and_eld_object_types() {
    let c = config("b99100");
    assert_eq!(
        (c.object_type, c.sample_rate, c.channels),
        (23, 48_000, Some(2))
    );
    // 31 escapes to six more bits, plus 32.
    let c = config("f8e64000");
    assert_eq!(
        (c.object_type, c.sample_rate, c.channels),
        (39, 48_000, Some(2))
    );
}

#[test]
fn refuses_unobserved_rates_and_short_configs() {
    // Index 13, 14 and 15 weren't observed.
    for i in 13u8..16 {
        let bytes = [0x10 | (i >> 1), (i << 7) | 0x08];
        assert!(matches!(
            parse_audio_specific_config(&bytes),
            Err(Error::Unsupported { .. })
        ));
    }
    assert!(parse_audio_specific_config(&[0x11]).is_err());
    assert!(
        parse_audio_specific_config(&[0xF8]).is_err(),
        "escape cut short"
    );
}

#[test]
fn reads_adts_headers() {
    // ffmpeg: mono at 48 kHz, a 220-byte frame.
    let h = parse_adts(&hex("fff14c401b9ffcdc00")).unwrap();
    assert_eq!(
        (h.id, h.object_type, h.sample_rate, h.channels),
        (false, 2, 48_000, Some(1))
    );
    assert_eq!((h.frame_length, h.header_size), (220, 7));
    // Apple's HE-AAC: the header describes the 24 kHz core.
    let h = parse_adts(&hex("fff958a00420002120")).unwrap();
    assert_eq!(
        (h.id, h.object_type, h.sample_rate, h.channels),
        (true, 2, 24_000, Some(2))
    );
    // 2.1: configuration 0.
    let h = parse_adts(&hex("fff14c002c7ffca098")).unwrap();
    assert_eq!((h.channel_configuration, h.channels), (0, None));
}

#[test]
fn refuses_what_wasnt_observed_in_adts() {
    assert!(
        parse_adts(&hex("fff04c401b9ffcdc00")).is_err(),
        "the bit always set, clear"
    );
    assert!(
        parse_adts(&hex("ffe14c401b9ffcdc00")).is_err(),
        "no sync word"
    );
    assert!(
        parse_adts(&hex("fff14c4000dffcdc00")).is_err(),
        "shorter than its header"
    );
    let whole = hex("fff14c401b9ffcdc00");
    for n in 0..6 {
        assert!(parse_adts(&whole[..n]).is_err(), "cut at {n}");
    }
}
