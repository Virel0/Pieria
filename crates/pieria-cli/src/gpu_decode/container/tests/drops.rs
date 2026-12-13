//! Frames a decoder makes no picture of leave the other pictures' times as they are: each
//! picture takes the time of the frame it came from, however many frames before it gave none.

use pieria_headers::hevc::{nal_header, parse_picture, parse_sequence, parse_slice_header};
use pieria_headers::nal::{emulation_prevented, length_prefixed, rbsp};

use super::*;

/// The H.265 test file's frames, its CodecPrivate, and each frame's time in milliseconds.
fn hevc() -> (Vec<u8>, Vec<Stored>) {
    frames(&file("hevc-open-gop-176x144.mkv"))
}

/// The times, in nanoseconds, the pictures of `frames` stored as given should have: their own,
/// in presentation order from the earliest, less those of the frames at `left_out`.
fn own_times(frames: &[(i64, Vec<u8>)], left_out: &[usize]) -> Vec<i64> {
    let mut ms: Vec<i64> = (0..frames.len())
        .filter(|i| !left_out.contains(i))
        .map(|i| frames[i].0)
        .collect();
    ms.sort_unstable();
    ms.iter().map(|t| (t - ms[0]) * 1_000_000).collect()
}

/// Each frame as a list of NAL units.
fn units_of(frame: &[u8]) -> Vec<Vec<u8>> {
    length_prefixed(frame, 4)
        .unwrap()
        .iter()
        .map(|u| u.to_vec())
        .collect()
}

/// NAL units as a frame stores them, each after its 4-byte length.
fn frame_of(units: &[Vec<u8>]) -> Vec<u8> {
    let mut out = Vec::new();
    for u in units {
        out.extend((u.len() as u32).to_be_bytes());
        out.extend(u);
    }
    out
}

fn hevc_type(unit: &[u8]) -> u8 {
    (unit[0] >> 1) & 0x3F
}

/// The decode-order places of the H.265 file's frames shown at `ms`.
fn place(frames: &[(i64, Vec<u8>)], ms: i64) -> usize {
    frames.iter().position(|f| f.0 == ms).unwrap()
}

fn plain(stored: Vec<Stored>) -> Vec<(i64, Vec<u8>)> {
    stored.into_iter().map(|(t, d, _)| (t, d)).collect()
}

#[test]
fn keeps_each_pictures_time_after_an_hevc_frame_it_cannot_read() {
    let (private, stored) = hevc();
    let mut frames = plain(stored);
    // A B-frame no other picture refers to (shown at 42 ms), its slice cut to three bytes.
    let cut = place(&frames, 42);
    let mut units = units_of(&frames[cut].1);
    let slice = units.iter_mut().find(|u| hevc_type(u) < 32).unwrap();
    slice.truncate(3);
    frames[cut].1 = frame_of(&units);
    let want = own_times(&frames, &[cut]);
    let broken = with_video("V_MPEGH/ISO/HEVC", private, frames);
    let (times, unshown) = output_times(&broken);
    assert_eq!(unshown, 1);
    assert_eq!(times, want);
}

#[test]
fn keeps_each_pictures_time_after_an_av1_temporal_unit_it_cannot_read() {
    let name = file("av1-access-256x144.webm");
    let source = std::fs::File::open(&name).unwrap();
    let limits = Limits::default();
    let mkv = pieria_mkv::read(&source, &limits).unwrap();
    let mut frames = Vec::new();
    pieria_mkv::each_frame(&source, &mkv, &[1], None, &limits, |f| {
        frames.push((f.timestamp, f.data));
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    // The fifth temporal unit's first OBU given a size past the unit's end.
    let broken_at = 4;
    let unit = &mut frames[broken_at].1;
    let has_extension = unit[0] & 0x04 != 0;
    unit[1 + usize::from(has_extension)] = 0x7F;
    let want = own_times(&frames, &[broken_at]);
    let private = mkv.tracks[0].codec_private.clone();
    let broken = with_video("V_AV1", private, frames);
    let (times, unshown) = output_times(&broken);
    assert_eq!(unshown, 1);
    assert_eq!(times, want);
}

#[test]
fn keeps_each_pictures_time_after_an_end_of_sequence_before_a_cra() {
    // An end of sequence after the frames before the second CRA picture: the CRA then starts a
    // sequence, so the decoder leaves its three RASL pictures out, and empties its buffer
    // without putting out the two pictures still waiting there (shown at 125 and 167 ms), as a
    // CRA picture that starts a sequence has NoOutputOfPriorPicsFlag set (H.265, C.5.2.2).
    let (private, stored) = hevc();
    let cra = stored.iter().skip(1).position(|f| f.2).unwrap() + 1;
    let mut frames = plain(stored);
    let mut units = units_of(&frames[cra - 1].1);
    units.push(vec![36 << 1, 0x01]);
    frames[cra - 1].1 = frame_of(&units);
    let mut left_out: Vec<usize> = (cra + 1..frames.len())
        .filter(|&i| frames[i].0 < frames[cra].0)
        .collect();
    assert_eq!(left_out.len(), 3);
    left_out.extend([place(&frames, 125), place(&frames, 167)]);
    let want = own_times(&frames, &left_out);
    let ended = with_video("V_MPEGH/ISO/HEVC", private, frames);
    let (times, unshown) = output_times(&ended);
    assert_eq!(unshown, 5);
    assert_eq!(times, want);
}

/// Bits of `bytes`, first bit first.
fn bits(bytes: &[u8]) -> Vec<bool> {
    bytes
        .iter()
        .flat_map(|b| (0..8).rev().map(move |i| b >> i & 1 == 1))
        .collect()
}

/// `bits` as bytes, the last padded with zeros.
fn bytes(bits: &[bool]) -> Vec<u8> {
    bits.chunks(8)
        .map(|c| (0..8).fold(0, |b, i| b << 1 | u8::from(c.get(i) == Some(&true))))
        .collect()
}

/// Reads an Exp-Golomb code at `at`, moving past it.
fn ue(bits: &[bool], at: &mut usize) -> u64 {
    let zeros = bits[*at..].iter().take_while(|b| !**b).count();
    *at += zeros + 1;
    let rest = bits[*at..*at + zeros]
        .iter()
        .fold(0u64, |v, &b| v << 1 | u64::from(b));
    *at += zeros;
    (1 << zeros) - 1 + rest
}

/// `pps` with `output_flag_present_flag` set (after its two IDs and
/// `dependent_slice_segments_enabled_flag`).
fn with_output_flags(pps: &[u8]) -> Vec<u8> {
    let mut b = bits(&rbsp(&pps[2..]));
    let mut at = 0;
    ue(&b, &mut at);
    ue(&b, &mut at);
    b[at + 1] = true;
    let mut out = pps[..2].to_vec();
    out.extend(emulation_prevented(&bytes(&b)));
    out
}

/// `slice`, the first segment of its picture, with `pic_output_flag` set to `shown` after its
/// `slice_type`, its header's byte alignment made again, and its data as it was. Its header
/// is `header_bits` long, alignment included.
fn with_output_flag(slice: &[u8], header_bits: u64, shown: bool) -> Vec<u8> {
    let data = rbsp(&slice[2..]);
    let header = usize::try_from(header_bits - 16).unwrap();
    let b = bits(&data[..header / 8]);
    let mut at = 1;
    let irap = (16..=23).contains(&hevc_type(slice));
    at += usize::from(irap); // no_output_of_prior_pics_flag
    ue(&b, &mut at); // slice_pic_parameter_set_id
    ue(&b, &mut at); // slice_type
    let aligned = b.iter().rposition(|&x| x).unwrap();
    let mut new = b[..at].to_vec();
    new.push(shown);
    new.extend(&b[at..aligned]);
    new.push(true);
    while !new.len().is_multiple_of(8) {
        new.push(false);
    }
    let mut payload = bytes(&new);
    payload.extend(&data[header / 8..]);
    let mut out = slice[..2].to_vec();
    out.extend(emulation_prevented(&payload));
    out
}

#[test]
fn keeps_each_pictures_time_after_a_picture_not_to_be_put_out() {
    // The picture parameter set made to carry pic_output_flag in every slice header, given
    // in the first frame, and the B-frame shown at 42 ms marked as not to be put out.
    let (private, stored) = hevc();
    let mut frames = plain(stored);
    let record = pieria_headers::config::parse_hevc_config(&private).unwrap();
    let one = |t: u8| record.units(t).next().unwrap().to_vec();
    let (sps_unit, pps_unit) = (one(33), one(34));
    let limits = Limits::default();
    let sps = parse_sequence(&sps_unit, &limits).unwrap();
    let flagged = with_output_flags(&pps_unit);
    let pps = parse_picture(&flagged, &sps).unwrap();
    assert!(pps.output_flag_present);
    let hidden = place(&frames, 42);
    for (i, frame) in frames.iter_mut().enumerate() {
        let mut units = units_of(&frame.1);
        for unit in units.iter_mut().filter(|u| hevc_type(u) < 32) {
            let header =
                parse_slice_header(unit, &sps, &pps_of(&pps_unit, &sps), None, &limits).unwrap();
            *unit = with_output_flag(unit, header.header_bits, i != hidden);
            let read = parse_slice_header(unit, &sps, &pps, None, &limits).unwrap();
            assert_eq!(read.pic_output_flag, i != hidden);
            assert_eq!(nal_header(unit).unwrap(), header.nal);
        }
        if i == 0 {
            units.insert(0, flagged.clone());
        }
        frame.1 = frame_of(&units);
    }
    let want = own_times(&frames, &[hidden]);
    let marked = with_video("V_MPEGH/ISO/HEVC", private, frames);
    let (times, unshown) = output_times(&marked);
    assert_eq!(unshown, 1);
    assert_eq!(times, want);
}

/// The picture parameter set in `unit`, read under `sps`.
fn pps_of(unit: &[u8], sps: &pieria_headers::hevc::Sps) -> pieria_headers::hevc::Pps {
    parse_picture(unit, sps).unwrap()
}

#[test]
fn refuses_a_frame_holding_two_pictures() {
    // The two B-frames shown at 42 and 125 ms stored as one frame.
    let (private, stored) = hevc();
    let mut frames = plain(stored);
    let (a, b) = (place(&frames, 42), place(&frames, 125));
    assert_eq!(b, a + 1);
    let second = frames.remove(b).1;
    frames[a].1.extend(second);
    let joined = with_video("V_MPEGH/ISO/HEVC", private, frames);
    let refused = try_output_times(&joined).unwrap_err();
    assert!(
        matches!(&refused, DecodeError::Unsupported(m) if m.contains("more than one picture")),
        "{refused:?}"
    );
}
