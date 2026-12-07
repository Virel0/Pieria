//! Reads any bytes as HE-AACv2's parametric stereo data, frame after frame with the reader's
//! state carried: each frame is cut off by a length byte and given a bit length and a first bit
//! from two more. Nothing panics, a frame read never takes more bits than it was given, and
//! every value the rows hold within its bands stays in the range the reader enforces. Each
//! frame read is then mixed into two channels from mono slots made from its bytes (a refused
//! one passes the mono slots), with the mixer's state carried, and a frame whose length byte is
//! odd stands for one without data, mixed again: every sample stays finite. The same frames
//! go through the decoder's path too, reader, mixer and synthesis banks together, with the top
//! of the range from the cut byte: every output sample stays finite.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_aac::ps::channels::{Channels, Data};
use pieria_aac::ps::hybrid::{MAX_SPLIT, REACH};
use pieria_aac::ps::mix::{Slots, Stereo};
use pieria_aac::ps::{MAX_CODED, MAX_ENVELOPES, Reader};
use pieria_aac::sbr::qmf::{Complex, LOW, MAX_SLOTS, SLOTS, SUBBANDS, Synthesis};

/// Mono slots from bytes, repeated, each in -1 to 1.
fn slots(bytes: &[u8]) -> Slots {
    let mut out = [[Complex::default(); SUBBANDS]; SLOTS];
    let mut values = bytes.iter().cycle().map(|&b| f32::from(b) / 128.0 - 1.0);
    if bytes.is_empty() {
        return out;
    }
    for c in out.iter_mut().flatten() {
        c.re = values.next().unwrap_or(0.0);
        c.im = values.next().unwrap_or(0.0);
    }
    out
}

fuzz_target!(|data: &[u8]| {
    let mut reader = Reader::new();
    let mut stereo = Stereo::new();
    let mut channels = Channels::new();
    let mut bank = Synthesis::new();
    let mut pcm = vec![0.0f32; 2 * SLOTS * SUBBANDS];
    let (mut left, mut right) = (
        [[Complex::default(); SUBBANDS]; SLOTS],
        [[Complex::default(); SUBBANDS]; SLOTS],
    );
    let mut data = data;
    for _ in 0..64 {
        let Some((&[size, start, cut], rest)) = data.split_first_chunk::<3>() else {
            return;
        };
        let len = usize::from(size).min(rest.len());
        let (frame, rest) = rest.split_at(len);
        data = rest;
        let start = usize::from(start % 8);
        let bits = (8 * len).saturating_sub(start + usize::from(cut % 8));
        let mono = slots(frame);
        let lookahead = [[Complex { re: 0.5, im: -0.5 }; MAX_SPLIT]; REACH];
        let mut low = [[Complex::default(); LOW]; MAX_SLOTS];
        for (to, from) in low.iter_mut().zip(mono.iter().cycle()) {
            to.copy_from_slice(&from[..LOW]);
        }
        let missing = size % 2 == 1;
        let given = if missing {
            Data::Missing
        } else {
            Data::Coded {
                bytes: frame,
                start,
                len: bits,
            }
        };
        let top = usize::from(cut / 8 % 2) * LOW + LOW;
        channels.frame(given, &mono, &low, top, &mut bank, &mut pcm);
        assert!(pcm.iter().all(|v| v.is_finite()));
        if missing {
            stereo.repeat(&mono, &lookahead, &mut left, &mut right);
            continue;
        }
        let Ok(f) = reader.read(frame, start, bits) else {
            stereo.refused(reader.refusal());
            stereo.bypass(&mono, &mut left, &mut right);
            continue;
        };
        stereo.frame(&f, &mono, &lookahead, &mut left, &mut right);
        assert!(
            left.iter()
                .chain(&right)
                .flatten()
                .all(|c| c.re.is_finite() && c.im.is_finite())
        );
        assert!(f.bits <= bits);
        assert!(f.envelopes <= MAX_CODED && f.held() <= MAX_ENVELOPES);
        let iid = if f.fine() { 15 } else { 7 };
        for row in &f.values[..f.held()] {
            if f.header.iid.is_some() {
                assert!(row.iid[..f.iid_bands()].iter().all(|v| v.abs() <= iid));
            }
            assert!(row.icc[..f.icc_bands()].iter().all(|v| (0..=7).contains(v)));
            assert!(row.ipd.iter().chain(&row.opd).all(|v| (0..=7).contains(v)));
        }
    }
});
