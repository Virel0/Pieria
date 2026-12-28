use pieria_gpu::encode::RateControl;

use super::*;
use crate::encode::error::EncodeError;
use crate::encode::params::Param;
use crate::encode::plan::{Codec, plan};
use crate::encode::stream::{Encoding, Hardware};
use crate::encode::testing::{hevc_low_power, settings};
use crate::ffi::Id;
use pieria_core::Limits;

/// What an encoder of made-up pictures gave: each one's bits and QP, the key pictures first in
/// their segments.
struct Coded {
    pictures: Vec<(u64, u8)>,
    again: usize,
}

impl Coded {
    /// The bits a second of `pictures`, at 30 of them.
    fn rate(pictures: &[(u64, u8)]) -> f64 {
        let bits: u64 = pictures.iter().map(|p| p.0).sum();
        bits as f64 * 30.0 / pictures.len() as f64
    }
}

/// Codes `count` pictures at 30 a second, a key picture every `interval`, as the encoding loop
/// does with two in flight. Picture `n` takes what `hard` says at QP 30, halving every `halves`
/// steps.
fn coded(
    rate: RateControl,
    (count, interval): (usize, usize),
    halves: f64,
    hard: impl Fn(usize, bool) -> f64,
) -> Coded {
    let mut s = settings(1280, 720, rate);
    s.gop = 1 << 15;
    let plan = plan(&s, Codec::Hevc, &hevc_low_power(), false).unwrap();
    let mut rate = Controller::new(&plan).unwrap();
    let mut done = Coded {
        pictures: Vec::new(),
        again: 0,
    };
    let mut flying = VecDeque::new();
    for n in 0..count {
        let key = n % interval == 0;
        if flying.len() == 2 || key {
            while flying.len() > if key { 0 } else { 1 } {
                let picture: (u64, u8) = flying.pop_front().unwrap();
                rate.took(picture.0);
                done.pictures.push(picture);
            }
        }
        let bits = |qp: u8| (hard(n, key) / ((f64::from(qp) - 30.0) / halves).exp2()) as u64;
        let mut qp = rate.next(key);
        if key && let Some(better) = rate.again(bits(qp)) {
            done.again += 1;
            qp = better;
        }
        flying.push_back((bits(qp), qp));
    }
    done.pictures.extend(flying);
    done
}

/// Pictures all as hard as each other, key pictures `key` times as hard.
fn steady(inter: f64, key: f64) -> impl Fn(usize, bool) -> f64 {
    move |_, k| if k { inter * key } else { inter }
}

#[test]
fn meets_the_rate_whatever_the_pictures_are_like() {
    for rate in [RateControl::Cbr(4_000_000), RateControl::Vbr(4_000_000)] {
        for halves in [5.0, 6.0, 8.0] {
            for (inter, key) in [(3e4, 20.0), (1e5, 6.0), (4e5, 3.0)] {
                for interval in [30, 90, 180] {
                    let done = coded(rate, (1800, interval), halves, steady(inter, key));
                    let whole = Coded::rate(&done.pictures);
                    // And every ten seconds of it once under way.
                    let parts = done.pictures[300..].chunks(300).map(Coded::rate);
                    for got in parts.chain([whole]) {
                        assert!(
                            (3.8e6..4.2e6).contains(&got),
                            "{rate:?}, {halves}, {inter} and {key}, {interval}: {got}"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn a_harder_scene_comes_back_to_the_rate_within_seconds() {
    for rate in [RateControl::Cbr(4_000_000), RateControl::Vbr(4_000_000)] {
        // Four times as hard from the 20th second on, the first of it like a key picture.
        let hard = |n: usize, key: bool| {
            let scene = if n >= 600 { 4e5 } else { 1e5 };
            scene * if key || n == 600 { 6.0 } else { 1.0 }
        };
        let done = coded(rate, (1800, 130), 6.0, hard);
        let first = Coded::rate(&done.pictures[600..720]);
        assert!(first < 6.5e6, "{rate:?}: {first} in the first four seconds");
        let later = Coded::rate(&done.pictures[900..]);
        assert!((3.8e6..4.2e6).contains(&later), "{rate:?}: {later}");
        // The QP moves by little from one picture to the next.
        for pair in done.pictures.windows(2) {
            assert!(pair[1].1.abs_diff(pair[0].1) <= 5, "{pair:?}");
        }
    }
}

#[test]
fn only_the_first_key_picture_is_coded_again_for_a_far_guess() {
    // So hard that the first guess is far off, and so easy.
    for inter in [1e4, 1e6] {
        let rate = RateControl::Vbr(4_000_000);
        let done = coded(rate, (900, 90), 6.0, steady(inter, 8.0));
        assert_eq!(done.again, 1, "{inter}");
    }
}

#[test]
fn keeps_to_the_qps_there_are() {
    for bits in [1, 1_000, u64::from(u32::MAX) / 2] {
        for inter in [0.0, 1.0, 1e12] {
            let rate = RateControl::Vbr(bits);
            let s = settings(320, 240, rate);
            let Ok(plan) = plan(&s, Codec::Hevc10, &hevc_low_power(), false) else {
                assert!(bits > 1_000, "refused by its level alone");
                continue;
            };
            let mut rate = Controller::new(&plan).unwrap();
            for n in 0..200 {
                let qp = rate.next(n % 50 == 0);
                assert!((10..=51).contains(&qp), "{bits}, {inter}: {qp}");
                let again = if n % 50 == 0 {
                    rate.again(inter as u64)
                } else {
                    None
                };
                assert!(again.is_none_or(|qp| (10..=51).contains(&qp)));
                rate.took(inter as u64);
            }
        }
    }
    let constant = settings(320, 240, RateControl::ConstantQp(20));
    let constant = plan(&constant, Codec::Hevc, &hevc_low_power(), false).unwrap();
    assert!(Controller::new(&constant).is_none());
}

/// A made-up H.265 driver whose pictures take fewer bytes at a coarser QP, each a slice of zeros.
#[derive(Default)]
struct Driver {
    slots: [Option<Vec<u8>>; 2],
    /// The QP each picture was asked for at, those coded again twice.
    qps: Vec<u8>,
    idr: [bool; 2],
}

impl Hardware for Driver {
    type Lent = ();
    fn slots(&self) -> usize {
        self.slots.len()
    }
    fn reconstructed(&self, index: usize) -> Id {
        index as Id
    }
    fn coded(&self, slot: usize) -> Id {
        slot as Id
    }
    fn upload(&mut self, slot: usize, _: &[u8]) -> Result<(), EncodeError> {
        assert!(self.slots[slot].is_none(), "a slot still in use");
        Ok(())
    }
    fn accept(&mut self, _: usize, (): ()) -> Result<(), EncodeError> {
        unreachable!("nothing is lent")
    }
    fn encode(&mut self, slot: usize, params: &[Param]) -> Result<(), EncodeError> {
        let idr = params.iter().any(|p| matches!(p, Param::HevcSequence(_)));
        assert!(
            !params.iter().any(|p| matches!(p, Param::RateControl(_))),
            "the driver has no rate to keep"
        );
        let base = params.iter().find_map(|p| match p {
            Param::HevcPicture(p) => Some(p.pic_init_qp),
            _ => None,
        });
        let delta = params.iter().find_map(|p| match p {
            Param::HevcSlice(p) => Some(p.slice_qp_delta),
            _ => None,
        });
        let qp = base.unwrap().checked_add_signed(delta.unwrap()).unwrap();
        self.qps.push(qp);
        let hard = if idr { 6e6 } else { 1e6 };
        let bytes = (hard / 8.0 / (f64::from(qp) / 6.0).exp2()) as usize;
        let mut coded = vec![0, 0, 0, 1, if idr { 0x26 } else { 0x02 }, 1];
        coded.resize(6 + bytes, 0xff);
        self.slots[slot] = Some(coded);
        self.idr[slot] = idr;
        Ok(())
    }
    fn peek(&mut self, slot: usize, out: &mut Vec<u8>, _: usize) -> Result<(), EncodeError> {
        assert!(self.idr[slot], "only a key picture is waited for");
        out.extend(self.slots[slot].as_ref().unwrap());
        Ok(())
    }
    fn read(&mut self, slot: usize, out: &mut Vec<u8>, _: usize) -> Result<(), EncodeError> {
        out.extend(self.slots[slot].take().unwrap());
        Ok(())
    }
}

#[test]
fn a_stream_comes_to_the_rate_it_was_asked_for() {
    let mut s = settings(320, 240, RateControl::Vbr(1_000_000));
    s.gop = 60;
    let plan = plan(&s, Codec::Hevc, &hevc_low_power(), false).unwrap();
    let mut encoding = Encoding::new(Driver::default(), plan, &Limits::default()).unwrap();
    let mut bytes = 0;
    for _ in 0..15 {
        let mut next = |_: &mut [u8]| Ok(true);
        let segment = encoding.encode_segment(&mut next, &mut Vec::new()).unwrap();
        assert_eq!(segment.pictures, 60);
        bytes += segment.bytes;
    }
    // 900 pictures at 30 a second.
    let rate = bytes as f64 * 8.0 / 30.0;
    assert!((0.95e6..1.05e6).contains(&rate), "{rate}");
}

/// Hardware follows a picture's QP only near the one its PPS names.
#[test]
fn every_qp_has_a_pps_beside_it_that_reads_back() {
    use crate::encode::hevc;
    use pieria_headers::hevc::{parse_picture, parse_sequence, parse_slice_header};
    use pieria_headers::nal::annex_b;
    let limits = Limits::default();
    let s = settings(1280, 720, RateControl::Vbr(4_000_000));
    let mut plan = plan(&s, Codec::Hevc, &hevc_low_power(), false).unwrap();
    let sps = hevc::sps(&plan);
    let sps = parse_sequence(annex_b(&sps)[0], &limits).unwrap();
    let sets = hevc::pps(&plan);
    let sets: Vec<_> = annex_b(&sets)
        .into_iter()
        .map(|unit| parse_picture(unit, &sps).unwrap())
        .collect();
    for (id, pps) in (0u32..).zip(&sets) {
        assert_eq!(u32::from(pps.pps_pic_parameter_set_id), id);
    }
    for qp in 10..=51 {
        plan.slice_qp = qp;
        for position in [0, 5] {
            let picture = pieria_gpu::encode::picture(position, 2, plan.log2_max_frame_num);
            let (mut bytes, _) = hevc::slice_header(&plan, &picture);
            bytes.extend([0xff; 4]);
            let pps = &sets[usize::from(hevc::pps_id(&plan))];
            let slice = parse_slice_header(annex_b(&bytes)[0], &sps, pps, None, &limits).unwrap();
            let delta = i32::from(slice.slice_qp_delta);
            assert!(delta.abs() <= 1, "{qp}: {delta}");
            assert_eq!(26 + i32::from(pps.init_qp_minus26) + delta, i32::from(qp));
        }
    }
}
