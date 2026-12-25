use super::*;
use crate::RateControl;
use crate::settings::Tuning;

const SPS_PPS: &[u8] = &[
    0, 0, 0, 1, 0x67, 0x64, 0, 0x28, 0, 0, 0, 1, 0x68, 0xee, 0x3c, 0x80,
];

/// A made-up encoder with a lookahead of `lag` pictures, as NVIDIA's driver was seen to behave:
/// it answers `NeedMoreInput` for the first `lag` pictures, then encodes one picture for each
/// picture submitted, and the rest at the end of the stream. Each picture comes out as one slice
/// whose second byte is the picture's first byte. Taking a picture it hasn't encoded fails the
/// test, as the driver crashed.
struct Fake {
    lag: usize,
    held: usize,
    /// Pictures submitted, and how many of them are encoded.
    submitted: usize,
    encoded: usize,
    /// Pictures taken.
    taken_count: usize,
    /// Per slot: the uploaded picture's first byte and whether it was submitted as IDR.
    slots: Vec<Option<(u8, Option<bool>)>>,
    /// Encodes every picture as an IDR picture, whatever was asked.
    always_idr: bool,
    taken: Vec<usize>,
}

impl Fake {
    fn new(slots: usize, lag: usize) -> Self {
        Self {
            lag,
            held: 0,
            submitted: 0,
            encoded: 0,
            taken_count: 0,
            slots: vec![None; slots],
            always_idr: false,
            taken: Vec::new(),
        }
    }
}

impl Hardware for Fake {
    fn parameter_sets(&self) -> &[u8] {
        SPS_PPS
    }
    fn upload(&mut self, slot: usize, picture: &[u8]) -> Result<(), Error> {
        assert!(self.slots[slot].is_none(), "slot {slot} is busy");
        self.slots[slot] = Some((picture[0], None));
        Ok(())
    }
    fn submit(&mut self, slot: Option<(usize, bool)>) -> Result<Submitted, Error> {
        let Some((slot, idr)) = slot else {
            self.encoded = self.submitted;
            return Ok(Submitted::Ready);
        };
        self.submitted += 1;
        let entry = self.slots[slot].as_mut().expect("submitted before upload");
        entry.1 = Some(idr);
        if self.held < self.lag {
            self.held += 1;
            return Ok(Submitted::NeedMoreInput);
        }
        self.encoded = self.submitted - self.lag;
        Ok(Submitted::Ready)
    }
    fn take(&mut self, slot: usize, out: &mut Vec<u8>, max: usize) -> Result<(), Error> {
        assert!(
            self.taken_count < self.encoded,
            "took a picture still in the lookahead"
        );
        self.taken_count += 1;
        let (first, idr) = self.slots[slot].take().expect("taken before upload");
        let idr = idr.expect("taken before submitted") || self.always_idr;
        let picture = [0, 0, 0, 1, if idr { 0x65 } else { 0x41 }, first];
        assert!(picture.len() <= max);
        out.extend_from_slice(&picture);
        self.taken.push(slot);
        Ok(())
    }
}

fn settings(gop: u32, lookahead: u8) -> Settings {
    Settings {
        width: 4,
        height: 2,
        frame_rate: [30, 1],
        rate_control: RateControl::ConstantQp(23),
        gop,
        preset: 4,
        tuning: Tuning::HighQuality,
        lookahead,
        adaptive_quantisation: false,
        sample_aspect_ratio: None,
    }
}

fn encode(encoder: &mut Encoder<Fake>, pictures: u8) -> Result<Vec<Packet>, Error> {
    let mut out = Vec::new();
    for n in 0..pictures {
        encoder.push(&[n; 12], &mut out)?;
    }
    encoder.finish(&mut out)?;
    Ok(out)
}

#[test]
fn segments_start_with_parameter_sets_and_an_idr_picture() {
    let mut encoder = Encoder::new(Fake::new(4, 0), settings(3, 0), &Limits::default()).unwrap();
    let packets = encode(&mut encoder, 7).unwrap();
    assert_eq!(packets.len(), 7);
    for (n, packet) in packets.iter().enumerate() {
        assert_eq!(packet.index, n as u64);
        assert_eq!(packet.idr, n % 3 == 0);
        let picture = if packet.idr {
            assert!(packet.bytes.starts_with(SPS_PPS));
            &packet.bytes[SPS_PPS.len()..]
        } else {
            &packet.bytes[..]
        };
        let kind = if packet.idr { 0x65 } else { 0x41 };
        assert_eq!(picture, [0, 0, 0, 1, kind, n as u8]);
    }
}

#[test]
fn pictures_stay_in_flight_past_the_lookahead_and_come_out_in_order() {
    // Lookahead 2, so 6 slots: the driver holds 2 pictures, and the encoder keeps 5 in flight.
    let settings = settings(4, 2);
    let mut encoder = Encoder::new(Fake::new(6, 2), settings, &Limits::default()).unwrap();
    let mut out = Vec::new();
    for n in 0..5 {
        encoder.push(&[n; 12], &mut out).unwrap();
    }
    assert!(out.is_empty(), "held in flight");
    encoder.push(&[5; 12], &mut out).unwrap();
    assert_eq!(out.len(), 1);
    for n in 6..12 {
        encoder.push(&[n; 12], &mut out).unwrap();
    }
    assert_eq!(out.len(), 7);
    encoder.finish(&mut out).unwrap();
    let order: Vec<u64> = out.iter().map(|p| p.index).collect();
    assert_eq!(order, (0..12).collect::<Vec<_>>());
    let slots: Vec<usize> = (0..12).map(|n| n % 6).collect();
    assert_eq!(encoder.hardware.taken, slots);
}

#[test]
fn refuses_a_driver_holding_more_than_its_lookahead() {
    // Lookahead 1, so 5 slots, against a driver that holds 6 pictures.
    let mut encoder = Encoder::new(Fake::new(5, 6), settings(4, 1), &Limits::default()).unwrap();
    let error = encode(&mut encoder, 8).unwrap_err();
    assert!(matches!(error, Error::Driver(_)), "{error}");
}

#[test]
fn refuses_an_idr_picture_inside_a_segment() {
    let mut fake = Fake::new(4, 0);
    fake.always_idr = true;
    let mut encoder = Encoder::new(fake, settings(4, 0), &Limits::default()).unwrap();
    let error = encode(&mut encoder, 3).unwrap_err();
    assert_eq!(error, Error::Driver("an IDR picture inside a segment"));
}

#[test]
fn stops_for_good_at_a_failure() {
    let mut fake = Fake::new(4, 0);
    fake.always_idr = true;
    let mut encoder = Encoder::new(fake, settings(4, 0), &Limits::default()).unwrap();
    let mut out = Vec::new();
    for n in 0..4 {
        encoder.push(&[n; 12], &mut out).unwrap();
    }
    assert!(
        encoder.push(&[4; 12], &mut out).is_err(),
        "picture 1 is an IDR picture"
    );
    assert!(encoder.push(&[5; 12], &mut out).is_err());
    assert!(encoder.finish(&mut out).is_err());
    assert_eq!(out.len(), 1, "nothing after the failure");
}

#[test]
fn refuses_pictures_of_the_wrong_size_and_after_the_end() {
    let mut encoder = Encoder::new(Fake::new(4, 0), settings(4, 0), &Limits::default()).unwrap();
    let mut out = Vec::new();
    assert!(encoder.push(&[0; 11], &mut out).is_err());
    encoder.finish(&mut out).unwrap();
    assert!(encoder.push(&[0; 12], &mut out).is_err());
}

#[test]
fn converts_planar_pictures_to_nv12() {
    let planar = [1, 2, 3, 4, 5, 6, 7, 8, 10, 11, 20, 21];
    let mut nv12 = Vec::new();
    nv12_from_yuv420p(&planar, 4, 2, &mut nv12);
    assert_eq!(nv12, [1, 2, 3, 4, 5, 6, 7, 8, 10, 20, 11, 21]);
}

/// A made-up AV1 encoder with no lookahead, whose pictures are those of an SVT-AV1 stream of
/// two segments of two frames, in order, as NVENC hands them over (no delimiter, no header).
struct Av1Fake {
    header: Vec<u8>,
    pictures: std::vec::IntoIter<Vec<u8>>,
    pending: Vec<usize>,
}

impl Hardware for Av1Fake {
    fn parameter_sets(&self) -> &[u8] {
        &self.header
    }
    fn upload(&mut self, slot: usize, picture: &[u8]) -> Result<(), Error> {
        assert_eq!(picture.len(), 64 * 64 * 3 / 2);
        self.pending.push(slot);
        Ok(())
    }
    fn submit(&mut self, _: Option<(usize, bool)>) -> Result<Submitted, Error> {
        Ok(Submitted::Ready)
    }
    fn take(&mut self, slot: usize, out: &mut Vec<u8>, _: usize) -> Result<(), Error> {
        assert_eq!(self.pending.remove(0), slot);
        out.extend(self.pictures.next().expect("a picture for each taken"));
        Ok(())
    }
}

#[test]
fn av1_pictures_come_out_as_temporal_units_with_the_header_before_each_key_frame() {
    use pieria_headers::av1::{kind, obus, temporal_units};
    let stream = include_bytes!("../../tests/files/av1-ipp-8-64x64.obu");
    let limits = Limits::default();
    let mut header = Vec::new();
    let mut pictures = Vec::new();
    for unit in temporal_units(stream, &limits).unwrap() {
        let mut picture = Vec::new();
        for obu in obus(unit).unwrap() {
            let bytes = &unit[obu.offset..obu.payload_offset + obu.payload.len()];
            match obu.obu_type {
                kind::SEQUENCE_HEADER => header = bytes.to_vec(),
                kind::TEMPORAL_DELIMITER => {}
                _ => picture.extend_from_slice(bytes),
            }
        }
        pictures.push(picture);
    }
    let fake = Av1Fake {
        header: header.clone(),
        pictures: pictures.clone().into_iter(),
        pending: Vec::new(),
    };
    let s = Settings {
        width: 64,
        height: 64,
        ..settings(2, 0)
    };
    let mut encoder = Encoder::with_codec(fake, Codec::Av1, s, &limits).unwrap();
    assert_eq!(encoder.parameter_sets(), header);
    assert_eq!(encoder.codec(), Codec::Av1);
    let mut out = Vec::new();
    for _ in 0..4 {
        encoder.push(&[0; 64 * 64 * 3 / 2], &mut out).unwrap();
    }
    encoder.finish(&mut out).unwrap();
    assert_eq!(out.len(), 4);
    for (n, packet) in out.iter().enumerate() {
        assert_eq!(packet.idr, n % 2 == 0);
        let lead = if packet.idr { &header[..] } else { &[] };
        assert_eq!(packet.bytes, [&[0x12, 0][..], lead, &pictures[n]].concat());
    }
}

#[test]
fn av1_refuses_a_driver_whose_sequence_header_is_for_another_depth() {
    let stream = include_bytes!("../../tests/files/av1-ipp-8-64x64.obu");
    let header = stream[2..].to_vec();
    let fake = Av1Fake {
        header,
        pictures: Vec::new().into_iter(),
        pending: Vec::new(),
    };
    let s = Settings {
        width: 64,
        height: 64,
        ..settings(2, 0)
    };
    assert!(Encoder::with_codec(fake, Codec::Av1_10, s, &Limits::default()).is_err());
}

#[test]
fn pictures_pushed_as_idr_start_segments_wherever_they_fall() {
    let mut encoder =
        Encoder::new(Fake::new(4, 0), settings(u32::MAX, 0), &Limits::default()).unwrap();
    let mut out = Vec::new();
    for n in 0..7u8 {
        if [0, 2, 5].contains(&n) {
            encoder.push_idr(&[n; 12], &mut out).unwrap();
        } else {
            encoder.push(&[n; 12], &mut out).unwrap();
        }
    }
    encoder.finish(&mut out).unwrap();
    let idr: Vec<bool> = out.iter().map(|p| p.idr).collect();
    assert_eq!(idr, [true, false, true, false, false, true, false]);
    for packet in &out {
        assert_eq!(packet.bytes.starts_with(SPS_PPS), packet.idr);
        let picture = packet.bytes.strip_prefix(SPS_PPS).unwrap_or(&packet.bytes);
        assert_eq!(picture[4], if packet.idr { 0x65 } else { 0x41 });
        assert_eq!(u64::from(picture[5]), packet.index);
    }
}

#[test]
fn flushing_takes_every_picture_and_the_stream_goes_on() {
    let mut encoder =
        Encoder::new(Fake::new(4, 0), settings(u32::MAX, 0), &Limits::default()).unwrap();
    let mut out = Vec::new();
    for n in 0..3u8 {
        encoder.push(&[n; 12], &mut out).unwrap();
    }
    encoder.flush(&mut out).unwrap();
    assert_eq!(out.iter().map(|p| p.index).collect::<Vec<_>>(), [0, 1, 2]);
    encoder.push_idr(&[3; 12], &mut out).unwrap();
    encoder.finish(&mut out).unwrap();
    assert_eq!(out.len(), 4);
    assert!(out[3].idr);
}

#[test]
fn flushing_is_refused_with_lookahead() {
    let mut encoder = Encoder::new(Fake::new(6, 2), settings(30, 2), &Limits::default()).unwrap();
    let mut out = Vec::new();
    encoder.push(&[0; 12], &mut out).unwrap();
    assert!(matches!(encoder.flush(&mut out), Err(Error::Settings(_))));
    assert!(out.is_empty());
}

#[test]
fn av1_segments_started_by_push_idr_get_the_header_and_a_fresh_unit() {
    use pieria_headers::av1::{kind, obus, temporal_units};
    // The same SVT-AV1 stream, key frames at 0 and 2, but the encoder set never to start a
    // segment on its own: only push_idr says where they start.
    let stream = include_bytes!("../../tests/files/av1-ipp-8-64x64.obu");
    let limits = Limits::default();
    let mut header = Vec::new();
    let mut pictures = Vec::new();
    for unit in temporal_units(stream, &limits).unwrap() {
        let mut picture = Vec::new();
        for obu in obus(unit).unwrap() {
            let bytes = &unit[obu.offset..obu.payload_offset + obu.payload.len()];
            match obu.obu_type {
                kind::SEQUENCE_HEADER => header = bytes.to_vec(),
                kind::TEMPORAL_DELIMITER => {}
                _ => picture.extend_from_slice(bytes),
            }
        }
        pictures.push(picture);
    }
    let fake = Av1Fake {
        header: header.clone(),
        pictures: pictures.clone().into_iter(),
        pending: Vec::new(),
    };
    let s = Settings {
        width: 64,
        height: 64,
        ..settings(u32::MAX, 0)
    };
    let mut encoder = Encoder::with_codec(fake, Codec::Av1, s, &limits).unwrap();
    let mut out = Vec::new();
    for n in 0..4 {
        let picture = [0; 64 * 64 * 3 / 2];
        if n % 2 == 0 {
            encoder.push_idr(&picture, &mut out).unwrap();
        } else {
            encoder.push(&picture, &mut out).unwrap();
        }
    }
    encoder.finish(&mut out).unwrap();
    for (n, packet) in out.iter().enumerate() {
        assert_eq!(packet.idr, n % 2 == 0, "{n}");
        let lead = if packet.idr { &header[..] } else { &[] };
        assert_eq!(packet.bytes, [&[0x12, 0][..], lead, &pictures[n]].concat());
    }
}
