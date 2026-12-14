use pieria_ts::{Descriptor, Program};

use super::*;

fn payload(pts: Option<u64>, data: &[u8]) -> Payload {
    Payload {
        pid: 0x100,
        offset: 0,
        pts,
        dts: None,
        data: data.to_vec(),
    }
}

fn stream(
    stream_type: u8,
    registration: Option<&[u8; 4]>,
    descriptors: Vec<Descriptor>,
) -> TsStream {
    TsStream {
        pid: 0x100,
        stream_type,
        language: None,
        registration: registration.copied(),
        descriptors,
        first_pts: None,
        last_pts: None,
    }
}

fn ts(packet_size: u64) -> TransportStream {
    TransportStream {
        packet_size,
        prefix: if packet_size == 192 { 4 } else { 0 },
        programs: vec![Program {
            number: 1,
            map_pid: 0x1000,
            clock_pid: 0x100,
            streams: Vec::new(),
        }],
    }
}

/// The start of an ADTS frame from ffmpeg's AAC encoder, and of its MPEG-1 layer II frame.
const ADTS: &[u8] = &[0xFF, 0xF1, 0x4C, 0x40, 0x1B, 0x9F, 0xFC, 0xDC, 0x00];
const LAYER_II: &[u8] = &[0xFF, 0xFD, 0xE4, 0xC4, 0xDB, 0xBC, 0x00, 0x00];
/// The first frame headers of LAME's MP3 in ffmpeg's transport streams: MPEG-1 at 32 kHz, and
/// MPEG-2 at 22.05 kHz.
const LAYER_III: &[u8] = &[0xFF, 0xFB, 0x58, 0x64];
const LAYER_III_LSF: &[u8] = &[0xFF, 0xF3, 0x40, 0xC4];

#[test]
fn names_mpeg_audio_layer_iii_by_its_frame_header() {
    let named = |stream_type: u8, data: &[u8]| {
        let packets = [payload(Some(0), data)];
        let own: Vec<&Payload> = packets.iter().collect();
        codec(&ts(188), &stream(stream_type, None, vec![]), &own)
    };
    assert_eq!(named(0x03, LAYER_III), Codec::Mp3);
    assert_eq!(named(0x04, LAYER_III_LSF), Codec::Mp3);
    // Without a frame header at the start of the first packet, it isn't told.
    assert_eq!(named(0x03, &[0, 0, 0, 0]), Codec::Other("ts.03".into()));
    assert_eq!(named(0x04, &[]), Codec::Other("ts.04".into()));
}

#[test]
fn takes_the_commonest_gap_between_packets_in_presentation_order() {
    // Frames of 3750 ticks (24 per second) in decode order, with B-frames.
    let times = [7500, 0, 3750, 15_000, 11_250, 22_500, 18_750];
    let packets: Vec<Payload> = times.iter().map(|&t| payload(Some(t), &[])).collect();
    let own: Vec<&Payload> = packets.iter().collect();
    assert_eq!(packet_duration(&own), Some(3750));
    // Across the 33-bit clock's wrap.
    let packets = [
        payload(Some(CLOCK_MASK - 1874), &[]),
        payload(Some(1876), &[]),
    ];
    let own: Vec<&Payload> = packets.iter().collect();
    assert_eq!(packet_duration(&own), Some(3751));
    // Packets without times, or one alone, give none.
    let packets = [payload(None, &[]), payload(Some(5), &[])];
    let own: Vec<&Payload> = packets.iter().collect();
    assert_eq!(packet_duration(&own), None);
}

#[test]
fn tells_adts_from_latm_by_the_first_packet_as_ffprobe_does() {
    let named = |s: TsStream, data: &[u8]| {
        let packets = [payload(Some(0), data)];
        let own: Vec<&Payload> = packets.iter().collect();
        codec(&ts(188), &s, &own)
    };
    // Two LOAS frames of 2 bytes each, and one whose length runs past the packet's end.
    let loas: &[u8] = &[0x56, 0xE0, 0x02, 0x20, 0x00, 0x56, 0xE0, 0x02, 0x20, 0x00];
    let cut: &[u8] = &[0x56, 0xE0, 0x09, 0x20, 0x00];
    let aac = || Descriptor {
        tag: 0x7C,
        data: vec![0x58],
    };
    let ac3 = || Descriptor {
        tag: 0x6A,
        data: vec![0x00],
    };
    // ffprobe named LATM so in streams of type 0x0F, and ADTS in type 0x11.
    assert_eq!(named(stream(0x0F, None, vec![]), loas), Codec::AacLatm);
    assert_eq!(named(stream(0x11, None, vec![]), ADTS), Codec::Aac);
    assert_eq!(named(stream(0x11, None, vec![]), cut), Codec::AacLatm);
    // Private data: LATM by its frames, with DVB's AAC descriptor too, but not under another
    // codec's descriptor.
    assert_eq!(named(stream(0x06, None, vec![]), loas), Codec::AacLatm);
    assert_eq!(named(stream(0x06, None, vec![aac()]), loas), Codec::AacLatm);
    assert_eq!(named(stream(0x06, None, vec![aac()]), ADTS), Codec::Aac);
    assert_eq!(named(stream(0x06, None, vec![ac3()]), loas), Codec::Ac3);
    assert_eq!(
        named(stream(0x06, None, vec![]), cut),
        Codec::Other("ts.06".into())
    );
    // Private sections and type 0x81, which ffprobe named data and AC-3, aren't LATM.
    assert_eq!(
        named(stream(0x05, None, vec![]), loas),
        Codec::Other("ts.05".into())
    );
    assert_eq!(named(stream(0x81, None, vec![]), loas), Codec::Ac3);
}

#[test]
fn names_some_private_types_by_type_alone_as_ffprobe_does() {
    let named = |stream_type: u8, data: &[u8]| {
        let packets = [payload(Some(0), data)];
        let own: Vec<&Payload> = packets.iter().collect();
        codec(&ts(188), &stream(stream_type, None, vec![]), &own)
    };
    // ffprobe named ADTS frames data under type 0x05, AC-3 under 0x81, E-AC-3 under 0x87 and
    // DTS under 0x8A; ADTS under 0x06, which its frames name, stays AAC.
    assert_eq!(named(0x05, ADTS), Codec::Other("ts.05".into()));
    assert_eq!(named(0x81, ADTS), Codec::Ac3);
    assert_eq!(named(0x87, ADTS), Codec::Eac3);
    assert_eq!(named(0x8A, ADTS), Codec::Dts);
    assert_eq!(named(0x06, ADTS), Codec::Aac);
}

#[test]
fn names_codecs_by_type_registration_and_first_packets() {
    let named = |ts: &TransportStream, s: TsStream, data: Option<&[u8]>| {
        let packets: Vec<Payload> = data.map(|d| payload(Some(0), d)).into_iter().collect();
        let own: Vec<&Payload> = packets.iter().collect();
        codec(ts, &s, &own)
    };
    let plain = ts(188);
    // H.222.0's own types.
    assert_eq!(named(&plain, stream(0x1B, None, vec![]), None), Codec::H264);
    assert_eq!(named(&plain, stream(0x24, None, vec![]), None), Codec::Hevc);
    assert_eq!(
        named(&plain, stream(0x02, None, vec![]), None),
        Codec::Mpeg2Video
    );
    assert_eq!(named(&plain, stream(0x0F, None, vec![]), None), Codec::Aac);
    // MPEG-1 audio by its layer.
    assert_eq!(
        named(&plain, stream(0x03, None, vec![]), Some(LAYER_II)),
        Codec::Mp2
    );
    // Registrations.
    assert_eq!(
        named(&plain, stream(0x06, Some(b"Opus"), vec![]), None),
        Codec::Opus
    );
    // DTS-UHD's descriptor.
    let uhd = Descriptor {
        tag: 0x7F,
        data: vec![0x21, 0],
    };
    assert_eq!(
        named(&plain, stream(0x06, None, vec![uhd]), None),
        Codec::DtsUhd
    );
    // Private data told by its first packet: ADTS is AAC; layer II, with the same sync word,
    // isn't.
    assert_eq!(
        named(&plain, stream(0x06, None, vec![]), Some(ADTS)),
        Codec::Aac
    );
    assert_eq!(
        named(&plain, stream(0x06, None, vec![]), Some(LAYER_II)),
        Codec::Other("ts.06".into())
    );
    assert_eq!(
        named(&plain, stream(0x06, None, vec![]), None),
        Codec::Other("ts.06".into())
    );
    // Blu-ray's LPCM, by its type in a Blu-ray stream, and not elsewhere.
    assert_eq!(
        named(&ts(192), stream(0x80, None, vec![]), None),
        Codec::Pcm
    );
    assert_eq!(
        named(&plain, stream(0x80, Some(b"HDMV"), vec![]), None),
        Codec::Pcm
    );
    assert_eq!(
        named(&plain, stream(0x80, None, vec![]), None),
        Codec::Other("ts.80".into())
    );
}

/// The start of `vc1-advanced.vc1` (`tests/files/make.sh`): its sequence header, of a 176x144
/// Advanced profile stream, and entry point.
const VC1: &[u8] = &[
    0, 0, 1, 0x0F, 0xCA, 0x3E, 0x05, 0x70, 0x47, 0x0A, 0x05, 0x78, 0x11, 0xF2, 0x80, 0x86, 0x02,
    0x02, 0x0C, 0x80, 0, 0, 1, 0x0E, 0x4C, 0x00, 0x80, 0x00,
];

#[test]
fn names_vc1_by_registration_or_its_sequence_header() {
    let named = |ts: &TransportStream, s: TsStream, data: Option<&[u8]>| {
        let packets: Vec<Payload> = data.map(|d| payload(Some(0), d)).into_iter().collect();
        let own: Vec<&Payload> = packets.iter().collect();
        codec(ts, &s, &own)
    };
    let plain = ts(188);
    assert_eq!(
        named(&plain, stream(0xEA, Some(b"VC-1"), vec![]), None),
        Codec::Vc1
    );
    // Blu-ray registers the whole stream as HDMV; the first packet's sequence header tells.
    assert_eq!(
        named(&ts(192), stream(0xEA, Some(b"HDMV"), vec![]), Some(VC1)),
        Codec::Vc1
    );
    assert_eq!(
        named(&plain, stream(0xEA, None, vec![]), Some(VC1)),
        Codec::Vc1
    );
    // A reserved profile, and a sequence header that isn't the packet's first unit.
    let mut reserved = VC1.to_vec();
    reserved[4] = 0x4A;
    let late = [&[0, 0, 1, 0x0D, 0xC0][..], VC1].concat();
    for data in [&reserved[..], &late[..], &[][..]] {
        assert_eq!(
            named(&plain, stream(0xEA, None, vec![]), Some(data)),
            Codec::Other("ts.EA".into())
        );
    }
    // Nor after other bytes, on private data; zero bytes before it are stuffing.
    let after = [&[0x12, 0x34, 0x56, 0x78, 0x9A, 0xBC, 0xDE, 0xF0][..], VC1].concat();
    assert_eq!(
        named(&plain, stream(0x06, None, vec![]), Some(&after)),
        Codec::Other("ts.06".into())
    );
    let stuffed = [&[0, 0][..], VC1].concat();
    assert_eq!(
        named(&plain, stream(0x06, None, vec![]), Some(&stuffed)),
        Codec::Vc1
    );
}

#[test]
fn describes_vc1_from_the_first_packet_with_a_sequence_header() {
    let packets = [
        payload(Some(0), &[0, 0, 1, 0x0D, 0x40]),
        payload(Some(3600), VC1),
    ];
    let own: Vec<&Payload> = packets.iter().collect();
    let s = stream(0xEA, Some(b"VC-1"), vec![]);
    let described = describe(&ts(188), &s, &own);
    let [(Codec::Vc1, Details::Video(v))] = described.as_slice() else {
        panic!("not VC-1 video: {described:?}");
    };
    assert_eq!((v.width, v.height, v.level), (176, 144, Some(1)));
    assert_eq!(
        (v.profile_name, v.sample_aspect_ratio),
        (Some("Advanced"), Some((12, 11)))
    );
    // 25 frames a second by the packets' times, as by the header.
    assert_eq!(v.frame_rate, Some((25, 1)));
}
