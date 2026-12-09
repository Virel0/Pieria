//! An NVENC driver whose every answer comes from the input: parameter sets and encoded pictures
//! of any bytes, uploads and submissions that fail, and pictures held back or handed over at any
//! point. Encoding through it never panics; every slot it's asked about is one it was given and
//! not yet emptied; and every picture that comes out is in order, an IDR picture exactly where a
//! segment starts, led by the parameter sets.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_core::Limits;
use pieria_nvenc::{Encoder, Error, Hardware, Packet, RateControl, Settings, Submitted, Tuning};

const SPS_PPS: &[u8] = &[0, 0, 0, 1, 0x67, 0x64, 0, 0x28, 0, 0, 0, 1, 0x68, 0xee, 0x3c, 0x80];

struct Driver<'a> {
    bytes: &'a [u8],
    at: usize,
    parameter_sets: Vec<u8>,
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
        assert_eq!(picture.len(), 12);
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
        let n = usize::from(self.byte() % 64);
        let picture = self.take_bytes(n).to_vec();
        assert!(picture.len() <= max);
        out.extend_from_slice(&picture);
        Ok(())
    }
}

fuzz_target!(|data: &[u8]| {
    let [gop, lookahead, sets, pictures, rest @ ..] = data else {
        return;
    };
    let settings = Settings {
        width: 4,
        height: 2,
        frame_rate: [30, 1],
        rate_control: RateControl::ConstantQp(23),
        gop: u32::from(gop % 8) + 1,
        preset: 4,
        tuning: Tuning::HighQuality,
        lookahead: lookahead % 4,
        adaptive_quantisation: false,
    };
    let mut driver = Driver {
        bytes: rest,
        at: 0,
        parameter_sets: Vec::new(),
        slots: vec![(false, false); settings.slots()],
    };
    driver.parameter_sets = if sets % 4 == 0 {
        let n = usize::from(sets / 4);
        driver.take_bytes(n).to_vec()
    } else {
        SPS_PPS.to_vec()
    };
    let sets = driver.parameter_sets.clone();
    let Ok(mut encoder) = Encoder::new(driver, settings, &Limits::default()) else {
        return;
    };
    let mut out: Vec<Packet> = Vec::new();
    for n in 0..pictures % 24 {
        if encoder.push(&[n; 12], &mut out).is_err() {
            break;
        }
    }
    let _ = encoder.finish(&mut out);
    for (i, packet) in out.iter().enumerate() {
        assert_eq!(packet.index, i as u64);
        assert_eq!(packet.idr, settings.starts_segment(packet.index));
        assert_eq!(packet.bytes.starts_with(&sets), packet.idr);
    }
});
