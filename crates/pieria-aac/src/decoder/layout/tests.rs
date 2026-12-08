use pieria_headers::aac::parse_adts;

use super::*;
use crate::testing::Writer;

/// One of the crate's test files.
fn file(name: &str) -> Vec<u8> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/files")
        .join(name);
    std::fs::read(path).unwrap()
}

/// An ADTS file's frames, each its header and its payload.
fn frames(name: &str) -> Vec<(Vec<u8>, Vec<u8>)> {
    let data = file(name);
    let mut out = Vec::new();
    let mut at = 0;
    while at < data.len() {
        let h = parse_adts(&data[at..]).unwrap();
        let frame = &data[at..at + h.frame_length];
        out.push((
            frame[..h.header_size].to_vec(),
            frame[h.header_size..].to_vec(),
        ));
        at += h.frame_length;
    }
    out
}

/// An ADTS frame of `header` around `payload`, its length made the payload's.
fn adts(header: &[u8], payload: &[u8]) -> Vec<u8> {
    let mut h = header.to_vec();
    let length = h.len() + payload.len();
    h[3] = (h[3] & 0xFC) | (length >> 11) as u8;
    h[4] = (length >> 3) as u8;
    h[5] = (h[5] & 0x1F) | ((length & 7) << 5) as u8;
    [h, payload.to_vec()].concat()
}

/// What decoding each frame gave: its channels, or the error.
fn decode_each(
    decoder: &mut Decoder,
    frames: &[(Vec<u8>, Vec<u8>)],
    adts_frames: bool,
) -> Vec<Result<u8, Error>> {
    let decode = |d: &mut Decoder, (h, p): &(Vec<u8>, Vec<u8>)| {
        if adts_frames {
            d.decode_adts(&adts(h, p)).map(|(b, _)| b.channels)
        } else {
            d.decode(p).map(|b| b.channels)
        }
    };
    frames.iter().map(|f| decode(decoder, f)).collect()
}

/// A program configuration's fields, after its type when `element`, onto `w`, aligned from
/// its start: front elements as (pair, tag), no side or back ones, profile 1 and rate `rate`.
fn program(w: &mut Writer, element: bool, front: &[(u32, u32)], rate: u32) {
    if element {
        w.put(5, 3);
    }
    w.put(0, 4).put(1, 2).put(rate, 4);
    w.put(front.len() as u32, 4).put(0, 8).put(0, 2 + 3 + 4 + 3);
    for &(pair, tag) in front {
        w.put(pair, 1).put(tag, 4);
    }
    w.put(0, ((8 - w.len() % 8) % 8) as u32).put(0, 8);
}

/// `payload` with `insert`'s program configurations written in at bit `at`.
fn splice(payload: &[u8], at: usize, insert: impl Fn(&mut Writer)) -> Vec<u8> {
    let bit = |i: usize| u32::from(payload[i / 8] >> (7 - i % 8) & 1);
    let mut w = Writer::default();
    for i in 0..at {
        w.put(bit(i), 1);
    }
    insert(&mut w);
    for i in at..payload.len() * 8 {
        w.put(bit(i), 1);
    }
    w.bytes()
}

/// A payload damaged to read as an empty program configuration, then zeros.
fn empty_program(payload: &[u8]) -> Vec<u8> {
    let mut damaged = vec![0; payload.len()];
    damaged[0] = 0xA0;
    damaged
}

fn invalid(r: &Result<u8, Error>) -> bool {
    matches!(r, Err(Error::Invalid { .. }))
}

fn unsupported(r: &Result<u8, Error>) -> bool {
    matches!(r, Err(Error::Unsupported { .. }))
}

#[test]
fn a_damaged_frame_leaves_the_layout_as_it_was() {
    // ffmpeg's hexagonal, its program in frame 0 only: frame 5 damaged to an empty program,
    // or to a stereo program without the elements, is stepped over, as ffmpeg steps over the
    // first; the frames after it keep their six channels.
    let clean = frames("ff-hexagonal-32k-chirp.aac");
    let mut stereo = Writer::default();
    program(&mut stereo, true, &[(1, 0)], 5);
    stereo.put(7, 3);
    for damage in [empty_program(&clean[5].1), stereo.bytes()] {
        let mut damaged = clean.clone();
        damaged[5].1 = damage;
        let header = parse_adts(&adts(&clean[0].0, &clean[0].1)).unwrap();
        let mut d = Decoder::from_adts(&header).unwrap();
        let got = decode_each(&mut d, &damaged, true);
        assert!(invalid(&got[5]), "{:?}", got[5]);
        let rest: Vec<_> = got.iter().enumerate().filter(|(i, _)| *i != 5).collect();
        assert!(
            rest.iter().all(|(_, r)| r.as_ref().ok() == Some(&6)),
            "{got:?}"
        );
        assert_eq!(d.program().unwrap().channels(), 6);
    }
}

#[test]
fn raw_frames_step_over_damage_that_reads_as_programs() {
    // A stereo stream's raw frames: frame 5 an empty program, frame 8 a program of three front
    // pairs, which isn't laid out. Each is a frame that doesn't decode, not the stream's end
    // and not a refusal of it.
    let clean = frames("ff-stereo-44k-clicks.aac");
    let mut damaged = clean.clone();
    damaged[5].1 = empty_program(&clean[5].1);
    let mut pairs = Writer::default();
    program(&mut pairs, true, &[(1, 0), (1, 1), (1, 2)], 4);
    pairs.put(7, 3);
    damaged[8].1 = pairs.bytes();
    let mut d = Decoder::new(44100, 2).unwrap();
    let got = decode_each(&mut d, &damaged, false);
    assert!(invalid(&got[5]) && invalid(&got[8]), "{got:?}");
    assert_eq!(
        got.iter().filter(|r| r.as_ref().ok() == Some(&2)).count(),
        14
    );
    assert_eq!(d.refusal(), None);
}

#[test]
fn he_aac_steps_over_damage_but_refuses_a_whole_frames_change_of_channels() {
    let clean = frames("at-he-stereo-48k-clicks.aac");
    let header = parse_adts(&adts(&clean[0].0, &clean[0].1)).unwrap();
    // Frame 5 damaged to an empty program.
    let mut damaged = clean.clone();
    damaged[5].1 = empty_program(&clean[5].1);
    let mut d = Decoder::from_adts(&header).unwrap();
    let got = decode_each(&mut d, &damaged, true);
    assert!(invalid(&got[5]), "{:?}", got[5]);
    assert_eq!(
        got.iter().filter(|r| r.as_ref().ok() == Some(&2)).count(),
        10
    );
    assert_eq!(d.refusal(), None);
    // A stereo program before frame 3's own elements, which decode by it: SBR goes on, as
    // ffmpeg's output does.
    let mut with_program = clean.clone();
    with_program[3].1 = splice(&clean[3].1, 0, |w| program(w, true, &[(1, 0)], 6));
    let mut d = Decoder::from_adts(&header).unwrap();
    let got = decode_each(&mut d, &with_program, true);
    assert!(got.iter().all(|r| r.as_ref().ok() == Some(&2)), "{got:?}");
    assert_eq!(d.refusal(), None);
    // A program of a single and the pair there, with a silent single: the channels change
    // under SBR, which isn't decoded with more than one element, so the stream is refused
    // from there on.
    let mut with_program = clean.clone();
    with_program[3].1 = splice(&clean[3].1, 0, |w| {
        program(w, true, &[(0, 0), (1, 0)], 6);
        w.put(0, 3).put(0, 4).long(100, 0, 0, 0).put(0, 3);
    });
    let mut d = Decoder::from_adts(&header).unwrap();
    let got = decode_each(&mut d, &with_program, true);
    assert!(
        got[..3].iter().all(|r| r.as_ref().ok() == Some(&2)),
        "{got:?}"
    );
    assert!(got[3..].iter().all(unsupported), "{got:?}");
    assert_eq!(
        d.refusal(),
        Some("SBR with a program configuration that changes the channels")
    );
    // The blocks given before keep their rate.
    assert_eq!(d.output_rate(), Some(48_000));
}

#[test]
fn sbr_with_a_program_in_the_deciding_frame_is_refused() {
    // Found by the fuzz target: configuration 2 in the config, which doesn't signal SBR; the
    // first frame a program of a single and a pair, the elements, and SBR data. The block once
    // held 4096 samples where its header said 3 channels of 2048.
    let mut frame = vec![
        0xa0, 0xa9, 0x00, 0x00, 0x00, 0x20, 0x00, 0xc5, 0xa0, 0x01, 0x83, 0x06, 0x0c, 0x18, 0x30,
        0x60, 0x00, 0xd0, 0x60, 0x01, 0x09, 0x80, 0x1a, 0x03, 0x40, 0xdf, 0x4c, 0x00,
    ];
    frame.resize(206, 0);
    frame.extend([0x01, 0xc0]);
    let mut d = Decoder::from_audio_specific_config(&[0x12, 0x90]).unwrap();
    let got = d.decode(&frame).map(|b| b.channels);
    assert!(unsupported(&got), "{got:?}");
    assert_eq!(
        d.refusal(),
        Some("SBR with more than two channels, or a low-frequency channel")
    );
    let block = d.block();
    assert_eq!(block.samples.len(), block.len * usize::from(block.channels));
}

#[test]
fn a_later_program_in_a_frame_is_read_past_as_ffmpeg_reads_it() {
    // A program of three front pairs, which isn't laid out, after a frame's first: ffmpeg makes
    // the frame an error when the first lays out 8 channels or fewer, and reads it past with
    // more.
    let pairs = |w: &mut Writer| program(w, true, &[(1, 0), (1, 1), (1, 2)], 3);
    let end_of_programs = |payload: &[u8], count: usize| {
        let mut bits = Bits::new(payload);
        for _ in 0..count {
            assert_eq!(bits.read(3).unwrap(), 5);
            Program::skip(&mut bits).unwrap();
        }
        payload.len() * 8 - bits.left()
    };
    let hexagonal = frames("ff-hexagonal-32k-chirp.aac");
    let mut damaged = hexagonal.clone();
    let at = end_of_programs(&hexagonal[0].1, 1);
    damaged[0].1 = splice(&hexagonal[0].1, at, pairs);
    let header = parse_adts(&adts(&hexagonal[0].0, &hexagonal[0].1)).unwrap();
    let mut d = Decoder::from_adts(&header).unwrap();
    let got = decode_each(&mut d, &damaged[..2], true);
    assert!(invalid(&got[0]), "{got:?}");
    assert_eq!(d.refusal(), None);
    // Ten channels, whose first frame already has a second program: a third is read past too.
    let ten = frames("program-order.aac");
    let mut more = ten.clone();
    let at = end_of_programs(&ten[0].1, 2);
    more[0].1 = splice(&ten[0].1, at, pairs);
    let header = parse_adts(&adts(&ten[0].0, &ten[0].1)).unwrap();
    let mut d = Decoder::from_adts(&header).unwrap();
    let got = decode_each(&mut d, &more, true);
    assert!(got.iter().all(|r| r.as_ref().ok() == Some(&10)), "{got:?}");
}

#[test]
fn programs_in_configs() {
    // AAC LC at 48000 Hz, configuration 0, then the program's fields.
    let config = |front: &[(u32, u32)], rate: u32, profile: u32| {
        let mut w = Writer::default();
        w.put(2, 5).put(3, 4).put(0, 4).put(0, 3);
        let start = w.len();
        program(&mut w, false, front, rate);
        let mut bytes = w.bytes();
        // The profile follows the 4-bit tag.
        let bit = start + 4;
        bytes[bit / 8] &= !(0xC0 >> (bit % 8));
        bytes[bit / 8] |= ((profile << 6) as u8) >> (bit % 8);
        bytes
    };
    // ffmpeg decodes whatever the profile and rate fields say.
    for (rate, profile) in [(3, 1), (4, 1), (15, 1), (3, 0), (3, 3)] {
        let d = Decoder::from_audio_specific_config(&config(&[(1, 0)], rate, profile));
        let channels = d.map(|d| d.program().map(Program::channels));
        assert_eq!(
            channels.ok(),
            Some(Some(2)),
            "rate {rate}, profile {profile}"
        );
    }
    // A program without channels: ffmpeg decodes nothing.
    let empty = Decoder::from_audio_specific_config(&config(&[], 3, 1));
    assert!(matches!(empty, Err(Error::Invalid { .. })), "{empty:?}");
}
