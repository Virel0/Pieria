use std::io;

use super::*;
use crate::encode::h264;
use crate::encode::plan::{Codec, plan as make_plan};
use crate::encode::testing::{full, h264 as plan_h264, low_power, settings};
use crate::ffi::enc_h264::PICTURE_INVALID;
use pieria_gpu::encode::{RateControl, Settings};

const IDR_SLICE: &[u8] = &[0, 0, 0, 1, 0x65, 0x88, 0x80];
const P_SLICE: &[u8] = &[0, 0, 0, 1, 0x41, 0x9a, 0x02];

/// What the made-up driver writes with an IDR picture's slice.
#[derive(Clone)]
enum Sets {
    /// Nothing: the encoder must lead with the parameter sets itself.
    None,
    /// These bytes.
    These(Vec<u8>),
}

/// A made-up driver: it encodes a picture as one slice of the right kind, after `sets` for an
/// IDR picture, and records what it was given.
struct Fake {
    sets: Sets,
    coded: Vec<Option<Vec<u8>>>,
    /// The reconstructed and reference surfaces of each slot's picture in flight.
    surfaces: Vec<Option<(Id, Option<Id>)>>,
    uploads: usize,
    /// The picture lent that each slot holds.
    lent: Vec<Option<std::rc::Rc<()>>>,
    idr_params: Vec<usize>,
    fail_read_at: Option<usize>,
    reads: usize,
}

impl Fake {
    fn new(sets: Sets) -> Self {
        Self {
            sets,
            coded: vec![None; 2],
            surfaces: vec![None; 2],
            uploads: 0,
            lent: vec![None; 2],
            idr_params: Vec::new(),
            fail_read_at: None,
            reads: 0,
        }
    }
}

impl Fake {
    /// Checks that the picture in `params` writes no surface a picture in flight writes or
    /// reads, and records its own.
    fn check_surfaces(&mut self, slot: usize, params: &[Param]) {
        let Some(Param::H264Picture(p)) =
            params.iter().find(|p| matches!(p, Param::H264Picture(_)))
        else {
            panic!("no picture parameters")
        };
        let written = p.curr_pic.picture_id;
        let first = p.reference_frames[0];
        let reference = (first.flags & PICTURE_INVALID == 0).then_some(first.picture_id);
        for (recon, read) in self.surfaces.iter().flatten() {
            assert_ne!(written, *recon, "a reconstruction in flight overwritten");
            assert_ne!(Some(written), *read, "a reference in flight overwritten");
        }
        self.surfaces[slot] = Some((written, reference));
    }
}

impl Hardware for Fake {
    type Lent = std::rc::Rc<()>;

    fn slots(&self) -> usize {
        self.coded.len()
    }

    fn reconstructed(&self, index: usize) -> Id {
        100 + index as Id
    }

    fn coded(&self, slot: usize) -> Id {
        200 + slot as Id
    }

    fn upload(&mut self, _slot: usize, picture: &[u8]) -> Result<(), EncodeError> {
        assert_eq!(picture.len(), 64 * 32 * 3 / 2);
        self.uploads += 1;
        Ok(())
    }

    fn accept(&mut self, slot: usize, picture: Self::Lent) -> Result<(), EncodeError> {
        assert!(self.lent[slot].is_none(), "a slot whose picture is held");
        self.lent[slot] = Some(picture);
        Ok(())
    }

    fn encode(&mut self, slot: usize, params: &[Param]) -> Result<(), EncodeError> {
        assert!(
            self.coded[slot].is_none(),
            "a slot reused before it was read"
        );
        self.check_surfaces(slot, params);
        let idr = params.iter().any(|p| matches!(p, Param::H264Sequence(_)));
        let bytes = match (&self.sets, idr) {
            (Sets::These(sets), true) => [sets.as_slice(), IDR_SLICE].concat(),
            (Sets::None, true) => IDR_SLICE.to_vec(),
            (_, false) => P_SLICE.to_vec(),
        };
        if idr {
            self.idr_params.push(params.len());
        }
        self.coded[slot] = Some(bytes);
        Ok(())
    }

    fn peek(&mut self, _: usize, _: &mut Vec<u8>, _: usize) -> Result<(), EncodeError> {
        panic!("H.264 is never encoded twice")
    }

    fn read(&mut self, slot: usize, out: &mut Vec<u8>, _max: usize) -> Result<(), EncodeError> {
        self.reads += 1;
        if self.fail_read_at == Some(self.reads) {
            return Err(EncodeError::Va("vaSyncSurface", 0x18));
        }
        out.extend(self.coded[slot].take().unwrap());
        self.surfaces[slot] = None;
        self.lent[slot] = None;
        Ok(())
    }
}

fn plan64(driver_headers: bool) -> Plan {
    let s = Settings {
        gop: 3,
        ..settings(64, 32, RateControl::ConstantQp(26))
    };
    make_plan(&s, Codec::H264, &low_power(), driver_headers).unwrap()
}

/// A source of `count` pictures.
fn pictures(count: u32) -> impl FnMut(&mut [u8]) -> io::Result<bool> {
    let mut left = count;
    move |_| {
        let more = left > 0;
        left = left.saturating_sub(1);
        Ok(more)
    }
}

#[test]
fn writes_segments_each_led_by_pieria_s_parameter_sets() {
    let plan = plan64(false);
    let sets = [h264::sps(&plan), h264::pps(&plan)].concat();
    let fake = Fake::new(Sets::These(sets.clone()));
    let mut encoding = Encoding::new(fake, plan, &Limits::default()).unwrap();
    let mut next = pictures(5);
    let mut out = Vec::new();
    let first = encoding.encode_segment(&mut next, &mut out).unwrap();
    assert_eq!(first.pictures, 3);
    let second = encoding.encode_segment(&mut next, &mut out).unwrap();
    assert_eq!(second.pictures, 2, "the input ran out");
    let third = encoding.encode_segment(&mut next, &mut out).unwrap();
    assert_eq!(third.pictures, 0);
    let segment = [sets.as_slice(), IDR_SLICE, P_SLICE, P_SLICE].concat();
    let rest = [sets.as_slice(), IDR_SLICE, P_SLICE].concat();
    assert_eq!(out, [segment, rest].concat());
    assert_eq!(first.bytes + second.bytes, out.len() as u64);
    assert_eq!(encoding.hardware.uploads, 5);
    // Sequence and picture parameters, the slice's, and the three packed headers.
    assert_eq!(encoding.hardware.idr_params, [6, 6]);
}

#[test]
fn leads_with_the_parameter_sets_where_the_driver_leaves_them_out() {
    let plan = plan64(false);
    let sets = [h264::sps(&plan), h264::pps(&plan)].concat();
    let mut encoding = Encoding::new(Fake::new(Sets::None), plan, &Limits::default()).unwrap();
    let mut out = Vec::new();
    encoding.encode_segment(&mut pictures(1), &mut out).unwrap();
    assert_eq!(out, [sets.as_slice(), IDR_SLICE].concat());
}

#[test]
fn keeps_the_driver_s_parameter_sets_and_holds_it_to_them() {
    let plan = plan64(true);
    let driver_sets = [h264::sps(&plan), h264::pps(&plan)].concat();
    let fake = Fake::new(Sets::These(driver_sets.clone()));
    let mut encoding = Encoding::new(fake, plan, &Limits::default()).unwrap();
    let mut out = Vec::new();
    let mut next = pictures(6);
    encoding.encode_segment(&mut next, &mut out).unwrap();
    assert_eq!(encoding.parameter_sets(), driver_sets);
    assert!(encoding.from_driver);
    // The sequence and picture parameters and the slice's, no packed headers.
    assert_eq!(encoding.hardware.idr_params, [3]);
    // The driver writes other sets with the next segment: refused.
    let other = Settings {
        width: 48,
        ..plan.settings
    };
    let other_plan = make_plan(&other, Codec::H264, &low_power(), true).unwrap();
    encoding.hardware.sets = Sets::These(h264::sps(&other_plan));
    let changed = encoding.encode_segment(&mut next, &mut out);
    assert_eq!(
        changed,
        Err(EncodeError::Output(
            "parameter sets other than the stream's"
        ))
    );
    assert!(encoding.encode_segment(&mut next, &mut out).is_err());
}

#[test]
fn refuses_driver_parameter_sets_for_another_size() {
    let plan = plan64(true);
    let other = Settings {
        width: 48,
        ..plan.settings
    };
    let other_plan = make_plan(&other, Codec::H264, &full(), true).unwrap();
    let wrong = [h264::sps(&other_plan), h264::pps(&other_plan)].concat();
    let mut encoding =
        Encoding::new(Fake::new(Sets::These(wrong)), plan, &Limits::default()).unwrap();
    let refused = encoding.encode_segment(&mut pictures(1), &mut Vec::new());
    assert!(matches!(refused, Err(EncodeError::Output(_))));
}

#[test]
fn leads_with_pieria_s_sets_where_the_driver_writes_none() {
    let plan = plan64(true);
    let sets = [h264::sps(&plan), h264::pps(&plan)].concat();
    let mut encoding = Encoding::new(Fake::new(Sets::None), plan, &Limits::default()).unwrap();
    let mut out = Vec::new();
    encoding.encode_segment(&mut pictures(2), &mut out).unwrap();
    assert_eq!(out, [sets.as_slice(), IDR_SLICE, P_SLICE].concat());
    assert_eq!(encoding.hardware.idr_params, [3], "no packed headers");
}

#[test]
fn stops_for_good_after_a_failure() {
    let mut fake = Fake::new(Sets::None);
    fake.fail_read_at = Some(2);
    let mut encoding = Encoding::new(fake, plan_h264(64, 32), &Limits::default()).unwrap();
    let mut next = pictures(10);
    let failed = encoding.encode_segment(&mut next, &mut Vec::new());
    assert_eq!(failed, Err(EncodeError::Va("vaSyncSurface", 0x18)));
    assert_eq!(
        encoding.encode_segment(&mut next, &mut Vec::new()),
        Err(EncodeError::Invalid(
            "the encoder stopped at an earlier failure"
        ))
    );
}

#[test]
fn passes_on_input_errors() {
    let mut encoding =
        Encoding::new(Fake::new(Sets::None), plan64(false), &Limits::default()).unwrap();
    let mut broken =
        |_: &mut [u8]| -> io::Result<bool> { Err(io::ErrorKind::UnexpectedEof.into()) };
    assert_eq!(
        encoding.encode_segment(&mut broken, &mut Vec::new()),
        Err(EncodeError::Input(io::ErrorKind::UnexpectedEof))
    );
}

#[test]
fn takes_pictures_in_buffers_of_the_callers_own() {
    let bytes = 64 * 32 * 3 / 2;
    let mut encoding =
        Encoding::new(Fake::new(Sets::None), plan64(false), &Limits::default()).unwrap();
    let mut lent = vec![vec![1; bytes], vec![2; bytes]];
    let mut taken = Vec::new();
    let mut next = |picture: &mut Vec<u8>| {
        let Some(own) = lent.pop() else {
            return Ok(false);
        };
        taken.push(std::mem::replace(picture, own));
        Ok(true)
    };
    let stats = encoding
        .encode_segment_from_buffers(&mut next, &mut Vec::new())
        .unwrap();
    assert_eq!(stats.pictures, 2);
    // The encoder's own buffer, then the first picture's, done with once uploaded.
    assert_eq!(taken, [vec![0; bytes], vec![2; bytes]]);
    let mut short = |picture: &mut Vec<u8>| {
        picture.pop();
        Ok(true)
    };
    assert_eq!(
        encoding.encode_segment_from_buffers(&mut short, &mut Vec::new()),
        Err(EncodeError::Invalid("a picture of another size"))
    );
}

#[test]
fn holds_a_picture_lent_until_its_bitstream_is_read() {
    use std::rc::Rc;
    let mut encoding =
        Encoding::new(Fake::new(Sets::None), plan64(false), &Limits::default()).unwrap();
    // Pictures lent, but for the second, which comes in host memory.
    let surfaces: Vec<Rc<()>> = (0..3).map(|_| Rc::new(())).collect();
    let held = |surfaces: &[Rc<()>]| -> Vec<bool> {
        surfaces.iter().map(|s| Rc::strong_count(s) > 1).collect()
    };
    let mut seen = Vec::new();
    let mut at = 0;
    let mut next = |_: &mut Vec<u8>| {
        seen.push(held(&surfaces));
        at += 1;
        Ok(match at {
            2 => Given::Buffer,
            1 | 3 => Given::Picture(Rc::clone(&surfaces[at - 1])),
            _ => Given::Nothing,
        })
    };
    let stats = encoding
        .encode_segment_from(&mut next, &mut Vec::new())
        .unwrap();
    assert_eq!(stats.pictures, 3);
    assert_eq!(encoding.hardware.uploads, 1);
    // Two are encoded at once: the first is let go only as the third comes.
    let first = [
        [false, false, false],
        [true, false, false],
        [false, false, false],
    ];
    assert_eq!(seen, first);
    assert_eq!(held(&surfaces), [false; 3], "the segment is out");
}

#[test]
fn leads_hevc_segments_with_three_parameter_sets() {
    use crate::encode::hevc;
    use crate::encode::testing::hevc_low_power;
    const HEVC_IDR: &[u8] = &[0, 0, 0, 1, 0x26, 0x01, 0xaf];
    const HEVC_P: &[u8] = &[0, 0, 0, 1, 0x02, 0x01, 0xd0];
    /// A made-up H.265 driver that leaves the packed parameter sets out of its output and
    /// takes P010 pictures.
    struct Hevc(Vec<Option<bool>>);
    impl Hardware for Hevc {
        type Lent = ();
        fn accept(&mut self, _slot: usize, (): ()) -> Result<(), EncodeError> {
            unreachable!("nothing is lent")
        }
        fn slots(&self) -> usize {
            self.0.len()
        }
        fn reconstructed(&self, index: usize) -> Id {
            index as Id
        }
        fn coded(&self, slot: usize) -> Id {
            slot as Id
        }
        fn upload(&mut self, _slot: usize, picture: &[u8]) -> Result<(), EncodeError> {
            assert_eq!(picture.len(), 64 * 32 * 3, "P010: two bytes a sample");
            Ok(())
        }
        fn encode(&mut self, slot: usize, params: &[Param]) -> Result<(), EncodeError> {
            self.0[slot] = Some(params.iter().any(|p| matches!(p, Param::HevcSequence(_))));
            Ok(())
        }
        fn peek(&mut self, _: usize, _: &mut Vec<u8>, _: usize) -> Result<(), EncodeError> {
            panic!("nothing is encoded twice at a constant QP")
        }
        fn read(&mut self, slot: usize, out: &mut Vec<u8>, _: usize) -> Result<(), EncodeError> {
            let idr = self.0[slot].take().unwrap();
            out.extend(if idr { HEVC_IDR } else { HEVC_P });
            Ok(())
        }
    }
    let s = Settings {
        gop: 3,
        ..settings(64, 32, RateControl::ConstantQp(26))
    };
    let plan = make_plan(&s, Codec::Hevc10, &hevc_low_power(), false).unwrap();
    let sets = [hevc::vps(&plan), hevc::sps(&plan), hevc::pps(&plan)].concat();
    let mut encoding = Encoding::new(Hevc(vec![None; 2]), plan, &Limits::default()).unwrap();
    let mut out = Vec::new();
    encoding.encode_segment(&mut pictures(4), &mut out).unwrap();
    encoding.encode_segment(&mut pictures(1), &mut out).unwrap();
    let first = [sets.as_slice(), HEVC_IDR, HEVC_P, HEVC_P].concat();
    assert_eq!(out, [first.as_slice(), &sets, HEVC_IDR].concat());
}
