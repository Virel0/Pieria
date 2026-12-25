//! An NVENC driver whose every answer comes from the input: parameter sets (or an AV1 sequence
//! header) and encoded pictures of any bytes, or real ones with a byte changed, uploads and
//! submissions that fail, and pictures held back or handed over at any point, for each codec.
//! Encoding through it never panics; every slot it's asked about is one it was given and not yet
//! emptied; and every picture that comes out is in order, an IDR picture (an AV1 key frame)
//! exactly where a segment starts, led by the parameter sets (after a temporal delimiter, in AV1).

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_core::Limits;
use pieria_headers::av1::{kind, obus, temporal_units};
use pieria_nvenc::{
    Codec, Encoder, Error, Hardware, Packet, RateControl, Settings, Submitted, Tuning,
};

const SPS_PPS: &[u8] = &[0, 0, 0, 1, 0x67, 0x64, 0, 0x28, 0, 0, 0, 1, 0x68, 0xee, 0x3c, 0x80];
const HEVC: &[u8] = include_bytes!("../../crates/pieria-nvenc/tests/files/hevc-main-64x48.h265");
const AV1: &[u8] = include_bytes!("../../crates/pieria-nvenc/tests/files/av1-ipp-8-64x64.obu");
const TEMPORAL_DELIMITER: [u8; 2] = [0x12, 0x00];

struct Driver<'a> {
    bytes: &'a [u8],
    at: usize,
    parameter_sets: Vec<u8>,
    /// Real pictures to hand back, in turn, when the input asks.
    real: Vec<Vec<u8>>,
    taken: usize,
    frame_bytes: usize,
    /// Per slot: uploaded, and submitted.
    slots: Vec<(bool, bool)>,
}

impl Driver<'_> {
    fn byte(&mut self) -> u8 {
        let b = self.bytes.get(self.at).copied().unwrap_or(0);
        self.at = self.at.saturating_add(1);
        b
    }

    fn take_bytes(&mut self, n: usize) -> &[u8] {
        let start = self.at.min(self.bytes.len());
        let end = start.saturating_add(n).min(self.bytes.len());
        self.at = end;
        &self.bytes[start..end]
    }
}

impl Hardware for Driver<'_> {
    fn parameter_sets(&self) -> &[u8] {
        &self.parameter_sets
    }

    fn upload(&mut self, slot: usize, picture: &[u8]) -> Result<(), Error> {
        assert_eq!(picture.len(), self.frame_bytes);
        let state = &mut self.slots[slot];
        assert!(!state.0, "slot {slot} uploaded twice");
        *state = (true, false);
        match self.byte() {
            0xff => Err(Error::Cuda { call: "cuMemcpy2D", code: 1 }),
            _ => Ok(()),
        }
    }

    fn submit(&mut self, slot: Option<(usize, bool)>) -> Result<Submitted, Error> {
        if let Some((slot, _)) = slot {
            let state = &mut self.slots[slot];
            assert!(state.0 && !state.1, "slot {slot} submitted without its picture");
            state.1 = true;
        }
        match self.byte() {
            0..=199 => Ok(Submitted::Ready),
            200..=249 => Ok(Submitted::NeedMoreInput),
            _ => Err(Error::Nvenc { call: "nvEncEncodePicture", status: 20 }),
        }
    }

    fn take(&mut self, slot: usize, out: &mut Vec<u8>, max: usize) -> Result<(), Error> {
        assert_eq!(self.slots[slot], (true, true), "slot {slot} taken before it was encoded");
        self.slots[slot] = (false, false);
        let choice = self.byte();
        let picture = if choice < 128 && !self.real.is_empty() {
            let mut picture = self.real[self.taken % self.real.len()].clone();
            if choice >= 64 && !picture.is_empty() {
                let at = usize::from(self.byte()) % picture.len();
                picture[at] ^= self.byte();
            }
            picture
        } else {
            let n = usize::from(self.byte() % 64);
            self.take_bytes(n).to_vec()
        };
        self.taken += 1;
        assert!(picture.len() <= max);
        out.extend_from_slice(&picture);
        Ok(())
    }
}

/// An H.265 stream's parameter sets and its pictures, split at its slices.
fn hevc_parts() -> (Vec<u8>, Vec<Vec<u8>>) {
    let starts: Vec<usize> = HEVC
        .windows(3)
        .enumerate()
        .filter(|(_, w)| *w == [0, 0, 1])
        .map(|(i, _)| if i > 0 && HEVC[i - 1] == 0 { i - 1 } else { i })
        .collect();
    let (sets, rest) = HEVC.split_at(starts[3]);
    let (idr, p) = rest.split_at(starts[4] - starts[3]);
    (sets.to_vec(), vec![idr.to_vec(), p.to_vec()])
}

/// An AV1 stream's sequence header and its pictures without delimiters or headers.
fn av1_parts() -> (Vec<u8>, Vec<Vec<u8>>) {
    let mut header = Vec::new();
    let mut pictures = Vec::new();
    for unit in temporal_units(AV1, &Limits::default()).unwrap() {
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
    (header, pictures)
}

fuzz_target!(|data: &[u8]| {
    let [codec, gop, lookahead, sets, pictures, rest @ ..] = data else {
        return;
    };
    let (codec, width, height) = match codec % 3 {
        0 => (Codec::H264, 4, 2),
        1 => (Codec::Hevc, 64, 48),
        _ => (Codec::Av1, 64, 64),
    };
    let settings = Settings {
        width,
        height,
        frame_rate: [30, 1],
        rate_control: RateControl::ConstantQp(23),
        gop: u32::from(gop % 8) + 1,
        preset: 4,
        tuning: Tuning::HighQuality,
        lookahead: lookahead % 4,
        adaptive_quantisation: false,
        sample_aspect_ratio: None,
    };
    let (real_sets, real) = match codec {
        Codec::Hevc => hevc_parts(),
        Codec::Av1 => av1_parts(),
        _ => (SPS_PPS.to_vec(), Vec::new()),
    };
    let frame_bytes = codec.frame_bytes(&settings) as usize;
    let mut driver = Driver {
        bytes: rest,
        at: 0,
        parameter_sets: Vec::new(),
        real,
        taken: 0,
        frame_bytes,
        slots: vec![(false, false); settings.slots()],
    };
    driver.parameter_sets = if sets % 4 == 0 {
        let n = usize::from(sets / 4);
        driver.take_bytes(n).to_vec()
    } else {
        real_sets
    };
    let Ok(mut encoder) = Encoder::with_codec(driver, codec, settings, &Limits::default()) else {
        return;
    };
    let sets = encoder.parameter_sets().to_vec();
    let picture = vec![0; frame_bytes];
    let mut out: Vec<Packet> = Vec::new();
    for _ in 0..pictures % 24 {
        if encoder.push(&picture, &mut out).is_err() {
            break;
        }
    }
    let _ = encoder.finish(&mut out);
    for (i, packet) in out.iter().enumerate() {
        assert_eq!(packet.index, i as u64);
        assert_eq!(packet.idr, settings.starts_segment(packet.index));
        if codec.is_av1() {
            let body = packet.bytes.strip_prefix(&TEMPORAL_DELIMITER[..]).unwrap();
            assert_eq!(body.starts_with(&sets), packet.idr);
        } else {
            assert_eq!(packet.bytes.starts_with(&sets), packet.idr);
        }
    }
});
