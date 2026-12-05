use super::*;
use crate::packet::parse;
use crate::pes;

/// Packets `pes` writes for `data` with `start`, each checked to be 188 bytes with the sync
/// byte, and the payload they carry joined up.
fn written(data: &[u8], start: Start) -> (Vec<u8>, Vec<u8>) {
    let mut out = Vec::new();
    let mut counter = 0;
    pes(&mut out, 0x100, &mut counter, data, start);
    assert_eq!(out.len() % PACKET, 0);
    let payload = out
        .chunks(PACKET)
        .flat_map(|p| parse(p, 0).unwrap().payload.to_vec())
        .collect();
    (out, payload)
}

const PLAIN: Start = Start {
    random_access: false,
    pcr: None,
};

#[test]
fn splits_a_pes_packet_into_whole_packets_stuffed_at_the_end() {
    // Sizes around each edge: one packet's room with and without an adaptation field, the
    // 183 bytes that leave a one-byte field of length 0, and several packets.
    for len in [1, 175, 176, 177, 182, 183, 184, 185, 367, 368, 1000] {
        let data: Vec<u8> = (0..len).map(|i| (i % 251) as u8).collect();
        for start in [
            PLAIN,
            Start {
                random_access: true,
                pcr: None,
            },
            Start {
                random_access: true,
                pcr: Some(55_530),
            },
        ] {
            let (out, payload) = written(&data, start);
            assert_eq!(payload, data, "{len} bytes, {start:?}");
            let first = parse(&out[..PACKET], 0).unwrap();
            assert!(first.unit_start);
            assert_eq!(first.random_access, start.random_access);
            let counters: Vec<u8> = out.chunks(PACKET).map(|p| p[3] & 0x0F).collect();
            assert!(counters.iter().enumerate().all(|(i, &c)| c == i as u8 % 16));
        }
    }
}

#[test]
fn a_packet_one_byte_short_gets_an_empty_adaptation_field() {
    let (out, _) = written(&[7; 183], PLAIN);
    assert_eq!(out.len(), PACKET);
    assert_eq!(
        &out[3..6],
        &[0x30, 0x00, 7],
        "field of length 0, then the data"
    );
    let (out, _) = written(&[7; 182], PLAIN);
    assert_eq!(
        &out[3..7],
        &[0x30, 0x01, 0x00, 7],
        "length 1: the flags byte alone"
    );
}

#[test]
fn writes_the_clock_reference_as_ffmpeg_does() {
    // ffmpeg's first video packet: adaptation field of 7 bytes, random access and PCR flags,
    // base 55530, the reserved bits set, extension 0.
    let (out, _) = written(
        &[0; 176],
        Start {
            random_access: true,
            pcr: Some(55_530),
        },
    );
    assert_eq!(&out[..6], &[0x47, 0x41, 0x00, 0x30, 0x07, 0x50]);
    assert_eq!(&out[6..12], &[0x00, 0x00, 0x6C, 0x75, 0x7E, 0x00]);
    assert_eq!(
        clock_reference((1 << 33) - 1),
        [0xFF, 0xFF, 0xFF, 0xFF, 0xFE, 0]
    );
}

#[test]
fn pes_headers_read_back_with_their_times() {
    let video = pes_header(VIDEO_ID, 0, -7_470, None);
    assert_eq!(&video[..9], &[0, 0, 1, 0xE0, 0, 0, 0x80, 0xC0, 10]);
    assert_eq!(
        pes::timestamps(&video),
        (Some(126_000), Some(118_530)),
        "the muxer's delay added"
    );
    let audio = pes_header(AUDIO_ID, -1_890, -1_890, Some(1_555));
    assert_eq!(&audio[..9], &[0, 0, 1, 0xC0, 0x06, 0x1B, 0x80, 0x80, 5]);
    assert_eq!(pes::timestamps(&audio), (Some(124_110), None));
    // Times wrap to 33 bits.
    let late = (1 << 33) - MUX_DELAY;
    assert_eq!(
        pes::timestamps(&pes_header(PRIVATE_ID, late - 1, late, None)),
        (Some((1 << 33) - 1), Some(0))
    );
    assert_eq!(
        pes::timestamps(&pes_header(VIDEO_ID, i64::MAX, i64::MIN, None)).0,
        Some(wrap(i64::MAX.wrapping_add(MUX_DELAY)))
    );
}

#[test]
fn tables_match_ffmpeg_byte_for_byte() {
    // From ffmpeg's chunks, after their pointer fields: the association table, and the map of
    // H.264 on 0x100 and AAC in French on 0x101.
    let pat = program_association(0x1000);
    assert_eq!(pat, hex("00b00d0001c100000001f0002ab104b2"));
    let pmt = program_map(
        0x100,
        &[
            (0x1B, 0x100, vec![]),
            (0x0F, 0x101, vec![0x0A, 4, b'f', b'r', b'a', 0]),
        ],
    )
    .unwrap();
    assert_eq!(
        pmt,
        hex("02b01d0001c10000e100f0001be100f0000fe101f0060a04667261001c0e899b")
    );
    let mut out = Vec::new();
    let mut counter = 15;
    section(&mut out, 0x1000, &mut counter, &pmt);
    assert_eq!(out.len(), PACKET);
    assert_eq!(&out[..5], &[0x47, 0x50, 0x00, 0x1F, 0x00]);
    assert_eq!(counter, 0, "the counter wraps");
    assert!(out[5 + pmt.len()..].iter().all(|&b| b == 0xFF));
}

#[test]
fn refuses_a_map_too_long_for_one_packet() {
    let streams: Vec<_> = (0..16)
        .map(|i| (0x0F, 0x101 + i, vec![0x0A, 4, b'e', b'n', b'g', 0]))
        .collect();
    assert!(program_map(0x100, &streams[..10]).is_ok());
    assert!(matches!(
        program_map(0x100, &streams),
        Err(Error::Unsupported { .. })
    ));
}

fn hex(s: &str) -> Vec<u8> {
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
        .collect()
}
