//! The arithmetic decoder against the encoder of H.265's 9.3.5, and the contexts' first states
//! against 9.3.2.2's formulas.

use pieria_headers::hevc::SliceType;

use super::*;
use crate::craft::{Encoder, Random, Writer};

mod plain;

/// One bin to code: with a context, bypass, or before termination.
#[derive(Debug, Clone, Copy)]
enum Bin {
    Decision(usize, bool),
    Bypass(bool),
    Terminate(bool),
}

fn random_bins(r: &mut Random, n: usize) -> Vec<Bin> {
    (0..n)
        .map(|_| match r.below(10) {
            0..=5 => {
                // Skewed bins, so the contexts adapt to both ends of their range.
                let at = r.below(CONTEXTS as u64) as usize;
                Bin::Decision(at, r.below(8) < (at as u64 % 8))
            }
            6..=8 => Bin::Bypass(r.one_in(2)),
            _ => Bin::Terminate(false),
        })
        .collect()
}

#[test]
fn what_the_encoder_codes_comes_back() {
    for seed in 1..30u64 {
        let mut r = Random(seed * 0x1234_5677);
        let contexts = initial(SliceType::B, seed % 2 == 0, (seed % 52) as i32);
        let mut bins = random_bins(&mut r, 400);
        bins.push(Bin::Terminate(true));
        let mut enc = Encoder::new(Writer::default(), contexts);
        for &bin in &bins {
            match bin {
                Bin::Decision(at, v) => enc.decision(at, v),
                Bin::Bypass(v) => enc.bypass(v),
                Bin::Terminate(v) => enc.terminate(v),
            }
        }
        let data = enc.out.bytes.clone();
        let mut dec = Cabac::new(&data, contexts);
        for (i, &bin) in bins.iter().enumerate() {
            let (got, want) = match bin {
                Bin::Decision(at, v) => (dec.decision(at), v),
                Bin::Bypass(v) => (dec.bypass(), v),
                Bin::Terminate(v) => (dec.terminate(), v),
            };
            assert_eq!(got, want, "seed {seed}, bin {i}: {bin:?}");
        }
        // Both ends leave the contexts in the same states, and the decoder stops on the
        // encoder's last byte.
        assert_eq!(dec.contexts, enc.contexts);
        assert_eq!(dec.next_byte(), data.len());
        assert!(!dec.overrun());
    }
}

#[test]
fn the_engine_starts_again_after_a_terminating_bin() {
    // A substream, three raw bytes as PCM samples are, then another substream.
    let contexts = initial(SliceType::I, false, 30);
    let mut enc = Encoder::new(Writer::default(), contexts);
    enc.decision(ctx::SPLIT_CU, true);
    enc.bypass_bits(0b1011, 4);
    enc.terminate(true);
    let raw_at = enc.out.bytes.len();
    enc.out.put(0xABCDEF, 24);
    enc.restart();
    enc.decision(ctx::SPLIT_CU, false);
    enc.bypass_bits(0b0110, 4);
    enc.terminate(true);
    let data = enc.out.bytes.clone();
    let mut dec = Cabac::new(&data, contexts);
    assert!(dec.decision(ctx::SPLIT_CU));
    assert_eq!(dec.bypass_bits(4), 0b1011);
    assert!(dec.terminate());
    assert_eq!(dec.next_byte(), raw_at);
    assert_eq!(dec.data()[raw_at..raw_at + 3], [0xAB, 0xCD, 0xEF]);
    dec.start(raw_at + 3);
    assert!(!dec.decision(ctx::SPLIT_CU));
    assert_eq!(dec.bypass_bits(4), 0b0110);
    assert!(dec.terminate());
    assert_eq!(dec.next_byte(), data.len());
}

#[test]
fn reading_past_the_data_is_noticed_and_bounded() {
    let mut dec = Cabac::new(&[0x55, 0xAA], initial(SliceType::P, false, 26));
    for _ in 0..10_000 {
        dec.decision(ctx::SIG);
        dec.bypass();
    }
    assert!(dec.overrun());
    assert!(dec.check().is_err());
}

#[test]
fn an_offset_that_is_not_below_the_range_is_refused() {
    // The first 9 bits, 509 to 511; the range starts at 510.
    let contexts = initial(SliceType::P, false, 26);
    let mut dec = Cabac::new(&[0xFE, 0xFF, 0xFF, 0x00, 0xFF, 0xFF], contexts);
    assert!(dec.check_start().is_ok());
    dec.start(2);
    assert!(dec.check_start().is_err(), "510");
    dec.start(4);
    assert!(dec.check_start().is_err(), "511");
}

#[test]
fn it_reads_and_stops_as_the_plain_engine_does() {
    // Random bytes, read from a random place to well past their end: every bin, the byte
    // reached and whether the data is overrun are the same after each.
    for seed in 1..400u64 {
        let mut r = Random(seed * 0x9E37_79B9);
        let data: Vec<u8> = (0..r.below(40)).map(|_| r.below(256) as u8).collect();
        let at = r.below(data.len() as u64 + 1) as usize;
        let contexts = initial(SliceType::P, false, 26);
        // Mostly one kind of bin or the other, so that both reach the words' ends.
        let bypasses = r.below(11);
        let mut dec = Cabac::new(&data, contexts);
        dec.start(at);
        let mut plain = plain::Plain::new(&data, at, contexts);
        for i in 0..2000 {
            let [got, want] = if r.below(10) < bypasses {
                [dec.bypass(), plain.bypass()]
            } else if r.one_in(20) {
                let ended = [dec.terminate(), plain.terminate()];
                assert_eq!(dec.next_byte(), plain.next_byte(), "seed {seed}, bin {i}");
                assert_eq!(dec.overrun(), plain.overrun(), "seed {seed}, bin {i}");
                if ended == [true, true] {
                    break;
                }
                ended
            } else {
                let at = r.below(CONTEXTS as u64) as usize;
                [dec.decision(at), plain.decision(at)]
            };
            assert_eq!(got, want, "seed {seed}, bin {i}");
            assert_eq!(dec.next_byte(), plain.next_byte(), "seed {seed}, bin {i}");
            assert_eq!(dec.overrun(), plain.overrun(), "seed {seed}, bin {i}");
        }
        assert_eq!(dec.contexts, plain.contexts, "seed {seed}");
    }
}

#[test]
fn first_states_follow_9_3_2_2() {
    // initValue 154 gives m = 0, n = 64: preCtxState 64 at every QP, the even state.
    let c = initial(SliceType::I, false, 26);
    assert_eq!(c[ctx::BYPASS], 1);
    assert_eq!(initial(SliceType::I, false, 51)[ctx::BYPASS], 1);
    // sao_merge: 153 gives m = 0, n = 56: preCtxState 56, so valMps 0 and pStateIdx 7.
    assert_eq!(c[ctx::SAO_MERGE], 7 << 1);
    // split_cu_flag's first context, 139: m = -5, n = 72; at QP 26, 72 - 9 = 63: state 0, MPS 0.
    assert_eq!(c[ctx::SPLIT_CU], 0);
    // At QP 0, preCtxState 72: valMps 1, pStateIdx 8.
    assert_eq!(initial(SliceType::I, false, 0)[ctx::SPLIT_CU], 8 << 1 | 1);
    // The QP is clipped to 0..51.
    assert_eq!(
        initial(SliceType::I, false, 80),
        initial(SliceType::I, false, 51)
    );
    // P and B slices swap tables with cabac_init_flag (9-7).
    assert_eq!(
        initial(SliceType::P, true, 30),
        initial(SliceType::B, false, 30)
    );
    assert_eq!(
        initial(SliceType::P, false, 30),
        initial(SliceType::B, true, 30)
    );
    assert_ne!(
        initial(SliceType::P, false, 30),
        initial(SliceType::B, false, 30)
    );
    // cu_skip_flag: 197, 185, 201 for both inter types (table 9-9).
    let p = initial(SliceType::P, false, 0);
    let state = |v: u8| {
        let pre = (i32::from(v & 15) << 3) - 16;
        if pre <= 63 {
            ((63 - pre) as u8) << 1
        } else {
            ((pre - 64) as u8) << 1 | 1
        }
    };
    assert_eq!(p[ctx::SKIP..ctx::SKIP + 3], [197, 185, 201].map(state));
}
