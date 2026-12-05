use pieria_headers::eac3::parse_dec3;
use pieria_headers::esds::parse_esds;

use super::*;

/// Bits from (value, width) fields, padded with zeros to `bytes`.
fn pack(fields: &[(u32, u32)], bytes: usize) -> Vec<u8> {
    let mut b = Bits::default();
    for &(value, n) in fields {
        b.put(value, n);
    }
    let mut out = b.finish();
    out.resize(bytes, 0);
    out
}

/// An E-AC-3 frame of 64 words at 48 kHz with six blocks: an independent substream (type 0)
/// or a dependent one (type 1) with `chanmap`, and Dolby Atmos's extension if `joc` is given.
fn eac3(
    stream_type: u32,
    id: u32,
    acmod: u32,
    lfe: u32,
    chanmap: Option<u32>,
    joc: Option<u32>,
) -> Vec<u8> {
    let mut f = vec![
        (0x0B77, 16),
        (stream_type, 2),
        (id, 3),
        (63, 11), // 64 words
        (0, 2),   // 48 kHz
        (3, 2),   // six blocks
        (acmod, 3),
        (lfe, 1),
        (16, 5), // bsid
        (31, 5), // dialnorm
        (0, 1),  // no compression gain
    ];
    if stream_type == 1 {
        f.push((u32::from(chanmap.is_some()), 1));
        if let Some(map) = chanmap {
            f.push((map, 16));
        }
    }
    f.extend_from_slice(&[(0, 1), (0, 1)]); // no mixing or informational metadata
    if stream_type == 0 {
        f.push((0, 1)); // convsync
    }
    match joc {
        Some(objects) => f.extend_from_slice(&[(1, 1), (1, 6), (0, 7), (1, 1), (objects, 8)]),
        None => f.push((0, 1)),
    }
    pack(&f, 128)
}

/// An AC-3 frame at 48 kHz and 64 kbit/s (256 bytes), in 3/2 with LFE.
fn ac3_frame() -> Vec<u8> {
    let fields = [
        (0x0B77, 16),
        (0, 16), // crc1
        (0, 2),  // 48 kHz
        (8, 6),  // 64 kbit/s
        (8, 5),  // bsid
        (1, 3),  // bsmod: music and effects
        (7, 3),  // 3/2
        (0, 2),  // cmixlev
        (0, 2),  // surmixlev
        (1, 1),  // LFE
    ];
    pack(&fields, 256)
}

#[test]
fn dac3_holds_the_frames_fields() {
    let built = dac3(&ac3_frame()).unwrap();
    let c = ac3::parse_dac3(&built).unwrap();
    assert_eq!(
        (c.sample_rate, c.bsid, c.bsmod, c.acmod, c.lfe, c.bit_rate),
        (48_000, 8, 1, 7, true, 64)
    );
    assert_eq!(built, [0x10, 0x7C, 0x80]);
    assert_eq!(
        dac3(&eac3(0, 0, 7, 1, None, None)),
        Err(invalid("an E-AC-3 frame where AC-3 was expected"))
    );
}

#[test]
fn dec3_describes_a_7_1_program_with_atmos() {
    let chanmap = u32::from(location::LS | location::RS | location::LRS_RRS);
    let mut unit = eac3(0, 0, 7, 1, None, None);
    unit.extend(eac3(1, 0, 6, 0, Some(chanmap), Some(16)));
    let next = eac3(0, 0, 7, 1, None, None);
    let built = dec3(&[unit.clone(), next].concat()).unwrap();
    assert_eq!(
        built,
        dec3(&unit).unwrap(),
        "the next access unit is left out"
    );
    let c = parse_dec3(&built).unwrap();
    // Two frames of 128 bytes per 1536 samples at 48 kHz: 64 kbit/s.
    assert_eq!((c.data_rate, c.joc), (64, Some(16)));
    let [s] = &c.substreams[..] else {
        panic!("one independent substream")
    };
    assert_eq!((s.acmod, s.lfe, s.bsid, s.dependents), (7, true, 16, 1));
    assert_eq!(s.chan_loc, Some(0x002), "Lrs and Rrs");
    assert_eq!(ac3::channel_count(s.locations()), 8);
}

#[test]
fn dec3_takes_an_ac3_frame_as_independent_substream_0() {
    let chanmap = u32::from(location::LS | location::RS | location::LRS_RRS);
    let unit = [ac3_frame(), eac3(1, 0, 6, 0, Some(chanmap), None)].concat();
    let c = parse_dec3(&dec3(&unit).unwrap()).unwrap();
    assert_eq!((c.data_rate, c.joc), (96, None));
    let s = c.substreams[0];
    assert_eq!(
        (s.bsid, s.bsmod, s.dependents, s.chan_loc),
        (8, 1, 1, Some(0x002))
    );
}

#[test]
fn dec3_lists_several_independent_substreams() {
    let unit = [eac3(0, 0, 2, 0, None, None), eac3(0, 1, 1, 0, None, None)].concat();
    let c = parse_dec3(&dec3(&unit).unwrap()).unwrap();
    let acmods: Vec<u8> = c.substreams.iter().map(|s| s.acmod).collect();
    assert_eq!(acmods, [2, 1]);
}

#[test]
fn dec3_refuses_what_it_cant_describe() {
    assert_eq!(
        dec3(&eac3(1, 0, 6, 0, None, None)),
        Err(invalid(
            "an E-AC-3 stream starting with a dependent substream"
        ))
    );
    assert_eq!(
        dec3(&[]),
        Err(invalid(
            "an E-AC-3 stream with no independent substream, or over 8"
        ))
    );
    let many: Vec<u8> = [eac3(0, 0, 2, 0, None, None)]
        .into_iter()
        .chain((0..16).map(|_| eac3(1, 0, 2, 0, None, None)))
        .flatten()
        .collect();
    assert_eq!(
        dec3(&many),
        Err(invalid(
            "an E-AC-3 substream with over 15 dependent substreams"
        ))
    );
}

#[test]
fn dops_is_the_opus_head_big_endian() {
    // 5.1: mapping family 1, four streams, two coupled.
    let mut head = b"OpusHead".to_vec();
    head.extend_from_slice(&[1, 6, 0x38, 0x01, 0x80, 0xBB, 0, 0, 0xFE, 0xFF, 1, 4, 2]);
    head.extend_from_slice(&[0, 4, 1, 2, 3, 5]);
    let built = dops(&head).unwrap();
    assert_eq!(
        built,
        [
            0, 6, 0x01, 0x38, 0, 0, 0xBB, 0x80, 0xFF, 0xFE, 1, 4, 2, 0, 4, 1, 2, 3, 5
        ]
    );
    assert_eq!(
        opus::parse_dops(&built).unwrap(),
        opus::parse_opus_head(&head).unwrap()
    );
    assert!(dops(b"OpusHead").is_err());
}

#[test]
fn dfla_keeps_streaminfo_alone_and_last() {
    let info: [u8; 34] = [
        0x10, 0, 0x10, 0, 0, 0, 0, 0, 0, 0, 0x0B, 0xB8, 0x01, 0x70, 0, 0, 0, 0, //
        0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    ];
    let mut header = b"fLaC".to_vec();
    header.extend_from_slice(&[0x00, 0, 0, 34]); // STREAMINFO, not last
    header.extend_from_slice(&info);
    header.extend_from_slice(&[0x84, 0, 0, 4, b'x', b'y', b'z', b'w']); // a last comment
    let built = dfla(&header).unwrap();
    assert_eq!(built[..8], [0, 0, 0, 0, 0x80, 0, 0, 34]);
    assert_eq!(built[8..], info);
    let s = flac::parse_dfla(&built).unwrap();
    assert_eq!(
        (s.sample_rate, s.channels, s.bits_per_sample),
        (48_000, 1, 24)
    );

    assert_eq!(
        dfla(&info),
        Err(invalid("a FLAC stream without its marker"))
    );
    let mut padding_first = b"fLaC".to_vec();
    padding_first.extend_from_slice(&[0x81, 0, 0, 0]);
    assert_eq!(
        dfla(&padding_first),
        Err(invalid("FLAC metadata not starting with STREAMINFO"))
    );
    assert!(dfla(b"fLaC").is_err());
}

#[test]
fn alac_wants_the_whole_cookie() {
    let cookie = [7; 24];
    assert_eq!(alac(&cookie).unwrap(), [&[0; 4][..], &cookie].concat());
    assert_eq!(alac(&cookie[..23]), Err(Error::Truncated { at: 23 }));
}

#[test]
fn esds_reads_back_whatever_its_sizes() {
    for len in [0, 2, 127, 128, 20_000] {
        let info = vec![0x11; len];
        let built = esds(9, object_type::AAC, 128_000, 96_000, Some(&info)).unwrap();
        let e = parse_esds(&built).unwrap();
        assert_eq!((e.es_id, e.object_type, e.stream_type), (9, 0x40, 5));
        assert_eq!(
            (e.buffer_size, e.max_bit_rate, e.avg_bit_rate),
            (0, 128_000, 96_000)
        );
        assert_eq!(e.decoder_specific_info, Some(info));
    }
    let mp3 = parse_esds(&esds(1, object_type::MP3, 0, 0, None).unwrap()).unwrap();
    assert_eq!((mp3.object_type, mp3.decoder_specific_info), (0x6B, None));
}

#[test]
fn bits_pad_the_last_byte() {
    assert_eq!(pack(&[(1, 1), (0, 6), (1, 2)], 2), [0x80, 0x80]);
    assert_eq!(
        pack(&[(0xFFFF_FFFF, 32), (0, 4), (0xF, 4)], 5),
        [0xFF, 0xFF, 0xFF, 0xFF, 0x0F]
    );
}
