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
        (c.channels, c.sbr_sample_rate, c.ps, c.ps_extension),
        (Some(1), Some(48_000), true, true)
    );
    // Without PS's extension, as Apple's mono HE-AAC writes it, and with it saying no.
    let c = config("138856e5a0");
    assert_eq!((c.ps, c.ps_extension), (false, false));
    let c = config("138856e5a54800");
    assert_eq!(
        (c.channels, c.sbr_sample_rate, c.ps, c.ps_extension),
        (Some(1), Some(44_100), false, true)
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
fn reads_aac_ssrs_config_as_lcs() {
    // ffmpeg's LC configs above with object type 3: what follows the channels reads alike,
    // the program and the SBR extension saying there's no SBR.
    let c = config("198856e500");
    assert_eq!(
        (c.object_type, c.sample_rate, c.channels, c.sbr),
        (3, 48_000, Some(1), Some(false))
    );
    let c = config("198004c4010020000c4c61766336332e312e31303256e500");
    assert_eq!(
        (c.object_type, c.channel_configuration, c.channels, c.sbr),
        (3, 0, Some(3), Some(false))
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
    assert_eq!((h.frame_length, h.header_size, h.raw_blocks), (220, 7, 1));
    // The same with its last 2 bits 3: four frames' payloads in one.
    assert_eq!(
        parse_adts(&hex("fff14c401b9fffdc00")).unwrap().raw_blocks,
        4
    );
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
    // A mono mixdown was not observed.
    let mut f = head.to_vec();
    f.extend([(0, 4), (1, 1), (0, 4), (0, 1), (0, 1)]);
    f.extend([(1, 5), (1, 5), (0, 8)]);
    let c = parse_audio_specific_config(&fields(&f)).unwrap();
    assert_eq!(c.channels, None);
    // A program whose profile or rate differs from its config's reads the same, as ffmpeg
    // decodes it.
    for (at, value) in [(6, 4), (6, 15), (5, 0), (5, 3)] {
        let mut f = head.to_vec();
        if let Some(field) = f.get_mut(at) {
            field.0 = value;
        }
        f.extend([(0, 4), (0, 1), (0, 1), (0, 1), (1, 5), (1, 5), (0, 8)]);
        let c = parse_audio_specific_config(&fields(&f)).unwrap();
        assert_eq!(c.channels, Some(2), "field {at} = {value}");
    }
    // A program without channels gives none: ffmpeg decodes nothing by it.
    let mut f = head.to_vec();
    for at in [7, 9] {
        if let Some(field) = f.get_mut(at) {
            field.0 = 0;
        }
    }
    f.extend([(0, 4), (0, 1), (0, 1), (0, 1), (0, 8)]);
    let c = parse_audio_specific_config(&fields(&f)).unwrap();
    assert_eq!(c.channels, None);
}

/// A coupling channel element gives no channel of its own, as ffprobe counts, and is read past
/// to the comment and the SBR extension after it.
#[test]
fn counts_no_channels_for_coupling_elements() {
    // LC, 24000 Hz, configuration 0; a program of a front single and a back single, tag 1,
    // and coupling element 27 (with independent switching); a two-byte comment; then SBR's
    // extension, to 48000 Hz.
    let mut f = vec![(2, 5), (6, 4), (0, 4), (0, 3)];
    f.extend([
        (0, 4),
        (1, 2),
        (6, 4),
        (1, 4),
        (0, 4),
        (1, 4),
        (0, 2),
        (0, 3),
    ]);
    f.extend([(1, 4), (0, 1), (0, 1), (0, 1), (1, 5), (1, 5), (0b11011, 5)]);
    f.extend([(0, 7), (2, 8), (0x41, 8), (0x42, 8)]);
    f.extend([(0x2B7, 11), (5, 5), (1, 1), (3, 4)]);
    let c = parse_audio_specific_config(&fields(&f)).unwrap();
    assert_eq!(
        (c.channels, c.sbr, c.sbr_sample_rate),
        (Some(2), Some(true), Some(48_000))
    );
}

#[test]
fn reads_he_aac_v2s_explicit_form() {
    // Object type 29, a 22050 core in mono, the output rate 44100, the core's type 2.
    let c =
        parse_audio_specific_config(&fields(&[(29, 5), (7, 4), (1, 4), (4, 4), (2, 5), (0, 3)]))
            .unwrap();
    assert_eq!(
        (c.object_type, c.sample_rate, c.sbr_sample_rate, c.ps, c.sbr),
        (2, 22_050, Some(44_100), true, Some(true))
    );
}

#[test]
fn says_whether_the_config_signals_sbr() {
    // ffmpeg's LC config says no; Apple's HE-AAC says yes; Apple's LC config says nothing.
    assert_eq!(config("118856e500").sbr, Some(false));
    assert_eq!(config("131056e598").sbr, Some(true));
    assert_eq!(config("1190").sbr, None);
}

/// A frame's raw data: `audio` bits standing for its audio, then `fills` (each a 4-bit
/// extension type and its payload bytes), then the end element and the padding to a byte,
/// all ones if `ones`.
fn raw_frame(audio: u32, fills: &[(u64, usize)], ones: bool) -> Vec<u8> {
    let mut f: Vec<(u64, u32)> = vec![(0b0110_1001_1011_0011 & ((1 << audio) - 1), audio)];
    let mut used = audio;
    for &(kind, bytes) in fills {
        f.push((0b110, 3));
        f.push((u64::try_from(bytes).unwrap(), 4));
        f.push((kind, 4));
        f.push((
            0xA5A5_A5A5 & ((1 << (8 * bytes - 4)) - 1),
            u32::try_from(8 * bytes - 4).unwrap(),
        ));
        used += 7 + 8 * u32::try_from(bytes).unwrap();
    }
    f.push((0b111, 3));
    used += 3;
    let pad = (8 - used % 8) % 8;
    f.push((if ones { (1 << pad) - 1 } else { 0 }, pad));
    fields(&f)
}

#[test]
fn finds_sbr_data_at_a_frames_end() {
    // SBR data (13) or SBR data with a CRC (14) right before the end element, with every
    // amount of padding after it, zero as Apple's encoder writes it or not as Fraunhofer's.
    for audio in 8..16 {
        assert!(sbr_at_end(&raw_frame(audio, &[(13, 3)], false)), "{audio}");
        assert!(sbr_at_end(&raw_frame(audio, &[(14, 3)], true)), "{audio}");
    }
    // A padding fill element after the SBR data.
    assert!(sbr_at_end(&raw_frame(12, &[(13, 3), (1, 2)], false)));
    // Only a padding fill element, or none.
    assert!(!sbr_at_end(&raw_frame(12, &[(1, 3)], false)));
    assert!(!sbr_at_end(&raw_frame(12, &[], false)));
    assert!(!sbr_at_end(&[]));
    // An end element in a frame's first bits, as fuzzing found: nothing comes before it.
    assert!(!sbr_at_end(&[0xE0]));
}

#[test]
fn tells_sbr_from_most_frames_only_for_mono_and_stereo() {
    let with = raw_frame(12, &[(13, 3)], false);
    let without = raw_frame(12, &[(1, 3)], false);
    let stream = |hits: usize, total: usize| -> Vec<&[u8]> {
        (0..total)
            .map(|i| {
                if i < hits {
                    with.as_slice()
                } else {
                    without.as_slice()
                }
            })
            .collect()
    };
    assert_eq!(sbr_in_frames(2, stream(8, 16)), Some(true));
    assert_eq!(sbr_in_frames(1, stream(16, 16)), Some(true));
    assert_eq!(sbr_in_frames(2, stream(2, 16)), Some(false));
    assert_eq!(sbr_in_frames(2, stream(4, 16)), None, "between");
    assert_eq!(sbr_in_frames(2, stream(7, 7)), None, "too few frames");
    assert_eq!(sbr_in_frames(6, stream(16, 16)), None, "5.1");
    // Only the first 16 count.
    assert_eq!(
        sbr_in_frames(2, stream(0, 40).into_iter().chain(stream(40, 40))),
        Some(false)
    );
}
