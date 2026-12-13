use super::*;
use crate::dts::{DtsKind, describe, speaker};
use crate::test_bits::pack;

type Fields = Vec<(u64, u32)>;

/// An asset descriptor from the fields after its size: works out the size field, counting
/// whole bytes from the descriptor's first bit, and pads to it, with `extra` spare bytes.
fn descriptor(fields: &[(u64, u32)], extra: u64) -> Fields {
    let bits: u64 = 9 + fields.iter().map(|f| u64::from(f.1)).sum::<u64>();
    let bytes = bits.div_ceil(8) + extra;
    let mut d = vec![(bytes - 1, 9)];
    d.extend_from_slice(fields);
    d.push((0, u32::try_from(bytes * 8 - bits).unwrap()));
    d
}

/// A substream header with static fields, one presentation, `assets.len()` assets, and the
/// mixing configurations' speaker masks (4 bits each), then the descriptors.
fn substream(mix: &[u64], assets: &[Fields]) -> Vec<u8> {
    let mut f: Fields = vec![
        (u64::from(SUBSTREAM_SYNC), 32),
        (0, 8),
        (0, 2), // index 0
        (0, 1), // short sizes
        (99, 8),
        (2047, 16),
        (1, 1), // static fields
        (2, 2),
        (3, 3), // 2048 samples
        (0, 1),
        (0, 3),                                        // one presentation
        (u64::try_from(assets.len()).unwrap() - 1, 3), // assets
        (1, 1),                                        // active substream mask
        (1, 8),                                        // active asset mask
        (u64::from(!mix.is_empty()), 1),
    ];
    if !mix.is_empty() {
        f.extend_from_slice(&[(0, 2), (0, 2), (u64::try_from(mix.len()).unwrap() - 1, 2)]);
        f.extend(mix.iter().map(|&m| (m, 4)));
    }
    f.extend(assets.iter().map(|_| (99, 16)));
    for a in assets {
        f.extend_from_slice(a);
    }
    pack(&f)
}

/// An asset's static fields up to its channel count: no type, language or text, then bit
/// depth, sample rate code and channels.
fn header(index: u64, bits: u64, rate: u64, channels: u64) -> Fields {
    vec![
        (index, 3),
        (0, 3),
        (bits - 1, 5),
        (rate, 4),
        (channels - 1, 8),
    ]
}

/// A lossless 7.1 asset: speaker feeds with a 16-bit mask, an embedded stereo downmix, no
/// remapping, no DRC or dialogue level, coding mode 0 with only XLL.
fn lossless_7_1() -> Fields {
    let mask = speaker::C | speaker::LR | speaker::LS_RS | speaker::LFE1 | speaker::LSR_RSR;
    let mut f = header(0, 24, 12, 8);
    f.extend_from_slice(&[
        (1, 1), // one-to-one speaker feeds
        (1, 1), // embedded stereo
        (0, 1), // no embedded 5.1
        (1, 1), // speaker mask
        (3, 2), // 16 bits
        (u64::from(mask), 16),
        (0, 3), // no remapping
        (0, 1),
        (0, 1),
        (0, 2), // coding mode 0
        (u64::from(components::XLL), 12),
        (99, 16), // nuExSSXLLFsize
        (0, 1),   // no XLL sync fields
        (0, 3),   // nuDTSHDStreamID
        (0, 1),   // not for a secondary decoder
        (0, 1),   // no Rev2 DRC
    ]);
    descriptor(&f, 0)
}

#[test]
fn reads_a_lossless_7_1_asset() {
    let s = parse_substream(&substream(&[], &[lossless_7_1()])).unwrap();
    assert_eq!((s.index, s.header_size, s.size), (0, 100, 2048));
    assert_eq!((s.static_fields, s.frame_duration), (true, Some(2048)));
    let a = s.assets[0];
    assert_eq!(
        (a.bit_depth, a.sample_rate, a.channels),
        (Some(24), Some(48_000), Some(8))
    );
    assert_eq!(a.speakers.map(crate::dts::speaker_count), Some(8));
    assert_eq!((a.coding_mode, a.components), (0, components::XLL));
    assert_eq!((a.size, a.one_to_one), (100, Some(true)));
    let place = XllPlace {
        offset: 0,
        size: 100,
        sync: None,
    };
    assert_eq!(a.xll, Some(place));
}

#[test]
fn places_lossless_data_after_the_components_before_it() {
    // Coding mode 0 with an XBR and an X96 component before XLL, which says where its sync
    // word is and how many frames to wait.
    let mut f = header(0, 24, 12, 2);
    f.extend_from_slice(&[
        (0, 1), // channels that aren't speaker feeds
        (0, 3), // representation type
        (0, 1),
        (0, 1),
        (0, 2),
        (
            u64::from(components::XBR | components::X96 | components::XLL),
            12,
        ),
        (199, 14), // nuExSSXBRFsize
        (49, 12),  // nuExSSX96Fsize
        (999, 16), // nuExSSXLLFsize
        (1, 1),    // XLL sync fields
        (2, 4),
        (3, 5), // a 4-bit delay
        (2, 4), // two frames
        (12, 16),
        (0, 3),
        (0, 1),
        (0, 1),
    ]);
    let a = parse_substream(&substream(&[], &[descriptor(&f, 0)]))
        .unwrap()
        .assets[0];
    assert_eq!(a.one_to_one, Some(false));
    let place = XllPlace {
        offset: 250,
        size: 1000,
        sync: Some((12, 2)),
    };
    assert_eq!(a.xll, Some(place));
}

/// A stereo asset coded at low bit rate: remapped to L/R from 2 decoded channels, then mixing
/// metadata with a custom DRC code, per-channel scales and a coefficient map per decoded channel.
fn lbr_asset() -> Fields {
    let mut f = header(1, 16, 12, 2);
    f.extend_from_slice(&[
        (1, 1),
        (1, 1), // speaker mask, 4 bits
        (0, 2),
        (u64::from(speaker::LR), 4),
        (1, 3), // one remapping set
        (u64::from(speaker::LR), 4),
        (1, 5),    // 2 decoded channels
        (0b11, 2), // left from both
        (0, 10),
        (0b01, 2), // right from one
        (0, 5),
        (0, 1), // DRC
        (0, 1), // dialogue level
        (1, 1), // mixing metadata present
        (0, 1),
        (0, 6),
        (3, 2), // custom DRC
        (0, 8),
        (1, 1), // per-channel scales: 3 outputs
        (0, 18),
        (0b101, 3), // channel 1 to two outputs
        (0, 12),
        (0b010, 3), // channel 2 to one
        (0, 6),
        (2, 2),   // low bit rate coding
        (99, 14), // nuExSSLBRFsize
        (0, 1),
        (0, 1), // not for a secondary decoder
        (0, 1), // no Rev2 DRC
    ]);
    f
}

#[test]
fn steps_over_mixing_metadata_and_speaker_remapping() {
    // Mixing on, one output configuration of C and L/R (3 speakers). A stereo asset coded at
    // low bit rate: remapped to L/R from 2 decoded channels, then mixing metadata with a
    // custom DRC code, per-channel scales and a coefficient map per decoded channel.
    let f = lbr_asset();
    let s = parse_substream(&substream(&[0x3], &[descriptor(&f, 0)])).unwrap();
    let a = s.assets[0];
    assert_eq!(
        (a.index, a.channels, a.speakers),
        (1, Some(2), Some(speaker::LR))
    );
    assert_eq!((a.coding_mode, a.components), (2, components::LBR));
    let frame = describe(&substream(&[0x3], &[descriptor(&f, 0)])).unwrap();
    assert_eq!(frame.kind(), DtsKind::Express);
}

#[test]
fn finds_each_asset_by_its_size() {
    // The first asset has two spare bytes at its end; the second must still be read.
    let mut lossy = header(1, 16, 13, 6);
    lossy.extend_from_slice(&[
        (0, 1), // not speaker feeds
        (2, 3), // Lt/Rt
        (0, 1),
        (0, 1),
        (0, 2),
        (u64::from(components::XBR | components::EXSS_CORE), 12),
        (99, 14), // nuExSSCoreFsize
        (0, 1),
        (99, 14), // nuExSSXBRFsize
        (0, 1),
        (0, 1),
    ]);
    let mut first = lossless_7_1();
    let pad = first.pop().unwrap();
    first[0].0 += 2;
    first.push((0, pad.1 + 16));
    let s = parse_substream(&substream(&[], &[first, descriptor(&lossy, 0)])).unwrap();
    assert_eq!(s.assets.len(), 2);
    let b = s.assets[1];
    assert_eq!(
        (b.index, b.sample_rate, b.representation_type),
        (1, Some(96_000), Some(2))
    );
    assert_eq!(b.components, components::XBR | components::EXSS_CORE);
}

#[test]
fn reads_assets_without_static_fields() {
    let fields = pack(&[
        (u64::from(SUBSTREAM_SYNC), 32),
        (0, 8),
        (1, 2),
        (1, 1), // long sizes
        (99, 12),
        (4095, 20),
        (0, 1),  // no static fields: one asset
        (9, 20), // its size
        (5, 9),  // a 6-byte descriptor: 44 bits, padded
        (0, 3),
        (0, 1),
        (0, 1),
        (0, 2),
        (u64::from(components::XBR), 12),
        (99, 14), // nuExSSXBRFsize
        (0, 1),
        (0, 1),
    ]);
    let s = parse_substream(&fields).unwrap();
    assert_eq!(
        (s.index, s.size, s.static_fields, s.frame_duration),
        (1, 4096, false, None)
    );
    let a = s.assets[0];
    assert_eq!(
        (a.channels, a.bit_depth, a.components),
        (None, None, components::XBR)
    );
    assert_eq!(describe(&fields).unwrap().kind(), DtsKind::HdHighResolution);
}

#[test]
fn refuses_broken_substreams() {
    let whole = substream(&[], &[lossless_7_1()]);
    let mut no_sync = whole.clone();
    no_sync[0] = 0;
    assert!(parse_substream(&no_sync).is_err());
    for n in 0..whole.len() {
        assert!(parse_substream(&whole[..n]).is_err(), "cut at {n}");
    }
    let mut too_small = lossless_7_1();
    too_small[0].0 = 3;
    assert!(
        parse_substream(&substream(&[], &[too_small])).is_err(),
        "a descriptor too small"
    );
    let mut remap_without_mask = header(0, 16, 12, 2);
    remap_without_mask.extend_from_slice(&[(1, 1), (0, 1), (1, 3), (0, 8)]);
    assert!(parse_substream(&substream(&[], &[descriptor(&remap_without_mask, 0)])).is_err());
}

/// A lossless 7.1 asset whose descriptor's reserved area holds `reserved` bits after its fields,
/// with Rev2 DRC of `rev2`'s version if any.
fn lossless_with(reserved: &[(u64, u32)], rev2: Option<u64>) -> Fields {
    let mut f = header(0, 24, 12, 8);
    f.extend_from_slice(&[
        (0, 1), // not speaker feeds
        (0, 3),
        (0, 1),
        (0, 1),
        (0, 2),
        (u64::from(components::XLL), 12),
        (99, 16),
        (1, 1), // XLL sync fields: buffer size, delay width 1, a delay, an offset
        (0, 4),
        (0, 5),
        (0, 1),
        (0, 16),
        (0, 3),
        (0, 1),
        (u64::from(rev2.is_some()), 1),
    ]);
    if let Some(version) = rev2 {
        // Version 1 has one value per 256 periods of the 2048-period frame; the specification
        // gives no layout for other versions, so nothing more is built for them.
        f.push((version, 4));
        if version == 1 {
            f.extend(std::iter::repeat_n((0x80, 8), 8));
        }
    }
    f.extend_from_slice(reserved);
    descriptor(&f, 0)
}

#[test]
fn tells_dts_x_by_what_follows_the_descriptors_fields() {
    let x = |reserved: &[(u64, u32)], rev2| {
        parse_substream(&substream(&[], &[lossless_with(reserved, rev2)]))
            .unwrap()
            .assets[0]
            .dts_x
    };
    // The 11 bits every DTS:X descriptor observed started with, then 53 more: 64 in all.
    let observed = [(DTS_X_START, 11), (0x0015_5000_0000_0000 >> 11, 53)];
    assert_eq!(x(&observed, None), Some(true));
    assert_eq!(x(&observed, Some(1)), Some(true), "after Rev2 DRC values");
    assert_eq!(x(&[], None), Some(false), "only the padding to a byte");
    assert_eq!(
        x(&[(0xABCD, 16)], None),
        None,
        "something else in the reserved area"
    );
    assert_eq!(
        x(&[(0, 64)], None),
        None,
        "64 bits that don't start as observed"
    );
    for version in [0, 2] {
        assert_eq!(
            x(&observed, Some(version)),
            None,
            "a Rev2 DRC version of unknown length"
        );
    }
    // An asset without the lossless extension isn't told either way.
    let s = parse_substream(&substream(&[0x3], &[descriptor(&lbr_asset(), 0)])).unwrap();
    assert_eq!(s.assets[0].dts_x, None);
}

#[test]
fn reads_descriptors_that_end_after_the_secondary_decoder_flag() {
    // As older encoders write them: no Rev2 DRC flag, the descriptor ending right after the
    // secondary decoder flag. Built to end exactly there: 9 + 3 + 21 + 1 + 3 + 1 + 1 + 2 + 2 +
    // 12 + 16 + 1 + 3 + 1 = 76 bits, then 4 bits of padding.
    let mut f = header(0, 24, 12, 8);
    f.extend_from_slice(&[
        (0, 1),
        (0, 3),
        (0, 1),
        (0, 1),
        (0, 2),
        (u64::from(components::XLL), 12),
        (99, 16),
        (0, 1),
        (0, 3), // nuDTSHDStreamID
        (0, 1), // bDecodeAssetInSecondaryDecoder, the last field
    ]);
    let d = descriptor(&f, 0);
    // The substream's next bytes start with a set bit, which mustn't be read as the Rev2 flag.
    let mut bytes = substream(&[], &[d]);
    bytes.push(0xFF);
    let a = parse_substream(&bytes).unwrap().assets[0];
    assert_eq!((a.components, a.dts_x), (components::XLL, Some(false)));
}
