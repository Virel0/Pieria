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
    // 2.1: configuration 0, and a program configuration follows: one pair in front and an
    // LFE channel, then ffmpeg's version as a comment, then the SBR extension saying no SBR.
    let c = config("118004c4010020000c4c61766336332e312e31303256e500");
    assert_eq!(
        (c.channel_configuration, c.channels, c.sbr_sample_rate),
        (0, Some(3), None)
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
    // The starts of ffmpeg's MPEG-1 layer II and layer III frames, which share the sync word.
    assert!(parse_adts(&hex("fffde4c4dbbc0000")).is_err(), "layer II");
    assert!(parse_adts(&hex("fffb54c400000000")).is_err(), "layer III");
    let whole = hex("fff14c401b9ffcdc00");
    for n in 0..6 {
        assert!(parse_adts(&whole[..n]).is_err(), "cut at {n}");
    }
}

/// Writes fields of the given widths, most significant bit first, padded to a byte with zeros.
fn fields(f: &[(u64, u32)]) -> Vec<u8> {
    let mut bits = Vec::new();
    for &(value, width) in f {
        bits.extend((0..width).rev().map(|i| (value >> i) & 1 == 1));
    }
    bits.chunks(8)
        .map(|c| {
            (0..8).fold(0, |b, i| {
                (b << 1) | u8::from(c.get(i).copied().unwrap_or(false))
            })
        })
        .collect()
}

#[test]
fn reads_program_configurations() {
    // ffmpeg's: 6.1 (a single and a pair in front, a pair and a single at the back, an LFE),
    // 7.1 wide, octagonal and quad, each with its version as a comment.
    for (hex_config, channels) in [
        ("118004c80900010884000c4c61766336332e312e31303256e500", 7),
        ("118004cc05000108c8000c4c61766336332e312e31303256e500", 8),
        ("118004c80c000108c8200c4c61766336332e312e31303256e500", 8),
        ("118004c4040021100c4c61766336332e312e31303256e500", 4),
        ("118004c8080001088400", 6),
    ] {
        let c = config(hex_config);
        assert_eq!(
            (c.channels, c.sbr_sample_rate),
            (Some(channels), None),
            "{hex_config}"
        );
    }
    // Apple's: octagonal, and HE-AAC quad, whose SBR extension follows the program.
    assert_eq!(config("118004c848000108c82000").channels, Some(8));
    let c = config("13000584040021100056e598");
    assert_eq!(
        (c.sample_rate, c.channels, c.sbr_sample_rate),
        (24_000, Some(4), Some(48_000))
    );
}

#[test]
fn reads_apples_configurations_7_and_11() {
    assert_eq!(config("11b8").channels, Some(8));
    assert_eq!(config("11d8").channels, Some(7));
    let c = config("133856e598");
    assert_eq!((c.channels, c.sbr_sample_rate), (Some(8), Some(48_000)));
}

#[test]
fn reads_he_aacs_explicit_form() {
    // Object type 5, the core's rate (24000) and channels (stereo), the output rate (48000),
    // the core's object type 2, then 3 zero bits.
    let c = parse_audio_specific_config(&fields(&[(5, 5), (6, 4), (2, 4), (3, 4), (2, 5), (0, 3)]))
        .unwrap();
    assert_eq!(
        (
            c.object_type,
            c.sample_rate,
            c.channels,
            c.sbr_sample_rate,
            c.ps
        ),
        (2, 24_000, Some(2), Some(48_000), false)
    );
    // The same with a program configuration: two fronts, two backs and an LFE, a matrix
    // mixdown and an associated data element, as the one such file observed had.
    let program = [
        (0, 4),
        (1, 2),
        (6, 4),
        (2, 4),
        (0, 4),
        (2, 4),
        (1, 2),
        (1, 3),
        (0, 4),
        (0, 1),
        (0, 1),
        (1, 1),
        (3, 3),
        (0, 1),
        (0, 4),
        (1, 1),
        (0, 4),
        (1, 1),
        (1, 4),
        (1, 1),
        (2, 4),
        (0, 4),
        (0, 4),
    ];
    let mut f = vec![(5, 5), (6, 4), (0, 4), (3, 4), (2, 5), (0, 3)];
    f.extend(program);
    let mut bytes = fields(&f);
    bytes.push(0); // no comment
    let c = parse_audio_specific_config(&bytes).unwrap();
    assert_eq!((c.channels, c.sbr_sample_rate), (Some(8), Some(48_000)));
}

#[test]
fn leaves_unobserved_program_forms_unknown() {
    let head = [
        (2, 5),
        (3, 4),
        (0, 4),
        (0, 3),
        (0, 4),
        (1, 2),
        (3, 4),
        (1, 4),
        (0, 4),
        (1, 4),
        (0, 2),
        (0, 3),
    ];
    // A mono mixdown, then a coupling channel element: neither was observed.
    for tail in [
        vec![(0, 4), (1, 1), (0, 4), (0, 1), (0, 1)],
        vec![(1, 4), (0, 1), (0, 1), (0, 1)],
    ] {
        let mut f = head.to_vec();
        f.extend(tail);
        f.extend([(1, 5), (1, 5), (0, 8)]);
        let c = parse_audio_specific_config(&fields(&f)).unwrap();
        assert_eq!(c.channels, None);
    }
    // A program whose rate differs from its config's is refused.
    let mut f = head.to_vec();
    if let Some(rate) = f.get_mut(6) {
        *rate = (4, 4);
    }
    f.extend([(0, 4), (0, 1), (0, 1), (0, 1), (1, 5), (1, 5), (0, 8)]);
    assert!(parse_audio_specific_config(&fields(&f)).is_err());
}
