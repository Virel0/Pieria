//! The sessions' order of calls, through the real types on a fake driver (`fake`): what is
//! destroyed when, who waits when, and what is said of a picture that went wrong.

use std::sync::mpsc::channel;
use std::time::Duration;

use pieria_core::Limits;

use super::context::{self, Context};
use super::fake::{FAILED, Fake};
use super::*;
use crate::encode::error::EncodeError;
use crate::error::DecodeError;
use crate::ffi::{FOURCC_NV12, STATUS_DECODING_ERROR, rt_format};
use crate::lent::Picture;
use crate::readback::Crop;

const SIZE: [u32; 2] = [64, 48];
const CROP: Crop = Crop {
    origin: [0, 0],
    size: SIZE,
    bytes: 1,
};
const COLOUR: Colour = Colour {
    siting: 6,
    full_range: false,
};
const BROKEN: Result<(), ffi::Status> = Err(STATUS_DECODING_ERROR);

fn decoder(display: Display, spare: usize) -> Result<Session, DecodeError> {
    let setup = Setup {
        profile: 0,
        rt_format: rt_format::YUV420,
        fourcc: FOURCC_NV12,
        extent: SIZE,
        slots: 2,
        spare,
        progressive: true,
    };
    Session::open(display, setup, &Limits::default())
}

fn encoder(display: &Arc<Display>) -> Result<EncodeSession, EncodeError> {
    let setup = EncodeSetup {
        profile: 0,
        entrypoint: 0,
        rt_format: rt_format::YUV420,
        fourcc: FOURCC_NV12,
        rate_control: 0,
        packed_headers: 0,
        size: SIZE,
        coded: SIZE,
        sample_bytes: 1,
        slots: 2,
        coded_capacity: 1,
    };
    EncodeSession::open(Arc::clone(display), setup, &Limits::default())
}

fn processor(display: &Arc<Display>, held: usize) -> Result<ProcessSession, DecodeError> {
    let setup = ProcessSetup {
        size: SIZE,
        rt_format: rt_format::YUV420,
        fourcc: FOURCC_NV12,
        held,
    };
    ProcessSession::open(display, setup)
}

/// Any buffer: the fake driver reads none of a decoder's.
#[derive(Clone, Copy)]
struct Bytes([u8; 4]);

impl decode::Param for Bytes {}

fn decode(session: &mut Session, slot: usize) {
    let any = Bytes([0; 4]);
    session.renew(slot).unwrap();
    session
        .decode(slot, &any, None::<&Bytes>, &[any], &any.0)
        .unwrap();
}

fn read(encoder: &mut EncodeSession, slot: usize) -> Result<(), EncodeError> {
    encoder.read(slot, &mut Vec::new(), 1)
}

fn lent(surface: Arc<Surface>) -> Picture {
    Picture::new(surface, CROP, SIZE)
}

/// The surfaces go only after the context, whether they were made with it or later.
#[test]
fn an_encoder_s_surfaces_go_after_its_context() {
    let (fake, display) = Fake::open();
    let display = Arc::new(display);
    let mut encoding = encoder(&display).unwrap();
    drop(display);
    for slot in [0, 1, 0] {
        encoding.encode(slot, &[]).unwrap();
        read(&mut encoding, slot).unwrap();
    }
    encoding.encode(1, &[]).unwrap();
    drop(encoding);
    fake.assert_over();
    let [context] = fake.when("destroy context")[..] else {
        panic!("one context");
    };
    let surfaces = fake.when("destroy surface");
    assert_eq!(surfaces.len(), 5, "three reconstructed and two source ones");
    assert!(surfaces.iter().all(|&s| s > context));
    assert!(fake.when("destroy buffer").iter().all(|&b| b < context));
}

/// A session whose opening fails at any call lets go of what it made by then in the same order.
#[test]
fn a_session_that_does_not_open_leaves_nothing() {
    let calls = ["create config", "create surfaces", "create context"];
    for call in calls {
        let (fake, display) = Fake::open();
        fake.fail(call, 0);
        assert!(decoder(display, 1).is_err(), "{call}");
        fake.assert_over();
        let (fake, display) = Fake::open();
        fake.fail(call, 0);
        assert!(processor(&Arc::new(display), 1).is_err(), "{call}");
        fake.assert_over();
    }
    for (call, count) in calls.map(|c| (c, 0)).into_iter().chain([
        ("create buffer", 0),
        // Once the context holds a buffer.
        ("create buffer", 1),
    ]) {
        let (fake, display) = Fake::open();
        fake.fail(call, count);
        assert!(encoder(&Arc::new(display)).is_err(), "{call}");
        fake.assert_over();
    }
    // And one whose source surfaces, made later, aren't.
    let (fake, display) = Fake::open();
    let mut encoding = encoder(&Arc::new(display)).unwrap();
    fake.fail("create surfaces", 0);
    assert!(encoding.encode(0, &[]).is_err());
    drop(encoding);
    fake.assert_over();
}

/// Pictures decoded, processed and lent go on past the sessions that made them, in any order, and a
/// surface past every context that read it.
#[test]
fn sessions_that_end_in_any_order_leave_nothing() {
    for order in [
        [0, 1, 2],
        [0, 2, 1],
        [1, 0, 2],
        [1, 2, 0],
        [2, 0, 1],
        [2, 1, 0],
    ] {
        let (fake, display) = Fake::open();
        let mut decoding = decoder(display, 2).unwrap();
        let mut processing = processor(decoding.display(), 2).unwrap();
        let mut encoding = encoder(decoding.display()).unwrap();
        for slot in [0, 1] {
            decode(&mut decoding, slot);
        }
        let (made, written) = (decoding.process(0, (&CROP, COLOUR), &mut processing)).unwrap();
        encoding
            .accept(0, Picture::new(made, CROP, written))
            .unwrap();
        encoding.encode(0, &[]).unwrap();
        let unscaled = lent(decoding.lend(1).unwrap());
        encoding.accept(1, unscaled).unwrap();
        encoding.encode(1, &[]).unwrap();
        decode(&mut decoding, 0);
        let waiting = decoding.process(0, (&CROP, COLOUR), &mut processing);
        let mut held: [Option<Box<dyn std::any::Any>>; 3] = [
            Some(Box::new(decoding)),
            Some(Box::new(processing)),
            Some(Box::new(encoding)),
        ];
        for n in order {
            held[n] = None;
            assert_eq!(fake.broken(), Vec::<String>::new(), "{order:?}");
        }
        drop(waiting);
        fake.assert_over();
    }
}

/// A session that ends has waited for every job of its, on pictures others hold too, so its context
/// is gone with it.
#[test]
fn a_session_that_ends_has_waited_for_its_jobs() {
    let (fake, display) = Fake::open();
    let mut decoding = decoder(display, 2).unwrap();
    let mut processing = processor(decoding.display(), 1).unwrap();
    let mut encoding = encoder(decoding.display()).unwrap();
    decode(&mut decoding, 0);
    let first = decoding.lend(0).unwrap();
    decode(&mut decoding, 1);
    let (made, _) = (decoding.process(1, (&CROP, COLOUR), &mut processing)).unwrap();
    drop(processing);
    assert!(!made.unfinished());
    assert_eq!(fake.left()[0], 2);
    encoding.accept(0, lent(Arc::clone(&first))).unwrap();
    encoding.encode(0, &[]).unwrap();
    drop(encoding);
    assert!(!first.unfinished());
    assert_eq!(fake.left()[0], 1);
    decode(&mut decoding, 0);
    let second = decoding.lend(0).unwrap();
    drop(decoding);
    assert!(!second.unfinished());
    assert_eq!(fake.left()[0], 0);
    drop((first, second, made));
    fake.assert_over();
}

/// An encoder that submits a job on a picture lent to it, while the decoder that lent it is ending,
/// has the driver finish it: neither keeps the other's surfaces, nor the display.
#[test]
fn a_decoder_that_ends_while_its_picture_is_encoded_leaves_nothing() {
    let (fake, display) = Fake::open();
    let mut decoding = decoder(display, 1).unwrap();
    let mut encoding = encoder(decoding.display()).unwrap();
    decode(&mut decoding, 0);
    encoding.accept(0, lent(decoding.lend(0).unwrap())).unwrap();
    decode(&mut decoding, 1);
    // Slot 0's surface was waited for; slot 1's is, once the job on slot 0's is in.
    let (back, encoded) = channel();
    fake.during("sync surface", move || {
        encoding.encode(0, &[]).unwrap();
        back.send(encoding).unwrap();
    });
    drop(decoding);
    let mut encoding = encoded.try_recv().unwrap();
    read(&mut encoding, 0).unwrap();
    drop(encoding);
    fake.assert_over();
}

/// What a job uses is never destroyed where the driver won't say that it's over.
#[test]
fn a_job_that_never_ends_keeps_what_it_uses() {
    let (fake, display) = Fake::open();
    let mut decoding = decoder(display, 0).unwrap();
    for slot in [0, 1] {
        decode(&mut decoding, slot);
    }
    fake.answer(decoding.surfaces()[1], FAILED);
    drop(decoding);
    assert_eq!(fake.broken(), Vec::<String>::new());
    assert_eq!(fake.left(), [1, 2, 3]);
    assert!(fake.when("terminate").is_empty());
}

/// A picture made from one that went wrong is said to have gone wrong too, to everybody who asks,
/// until its surface holds another.
#[test]
fn a_scaled_picture_goes_wrong_where_its_source_did() {
    let (fake, display) = Fake::open();
    let mut decoding = decoder(display, 2).unwrap();
    let mut processing = processor(decoding.display(), 0).unwrap();
    let mut encoding = encoder(decoding.display()).unwrap();
    decode(&mut decoding, 0);
    decode(&mut decoding, 1);
    fake.answer(decoding.surfaces()[0], STATUS_DECODING_ERROR);
    let (made, _) = (decoding.process(0, (&CROP, COLOUR), &mut processing)).unwrap();
    assert_eq!([made.wait(), made.wait()], [BROKEN; 2]);
    let refused = encoding.accept(0, lent(made)).unwrap_err();
    assert_eq!(
        refused,
        EncodeError::Va("vaSyncSurface", STATUS_DECODING_ERROR)
    );
    let (made, _) = (decoding.process(1, (&CROP, COLOUR), &mut processing)).unwrap();
    assert_eq!(made.wait(), Ok(()));
    drop((made, encoding, processing, decoding));
    fake.assert_over();
}

/// So is one that can't be lent, waited for where it's made.
#[test]
fn a_scaled_picture_of_no_spare_goes_wrong_at_once() {
    let (fake, display) = Fake::open();
    let mut decoding = decoder(display, 0).unwrap();
    let mut processing = processor(decoding.display(), 0).unwrap();
    decode(&mut decoding, 0);
    fake.answer(decoding.surfaces()[0], STATUS_DECODING_ERROR);
    let made = decoding.process(0, (&CROP, COLOUR), &mut processing);
    let wrong = DecodeError::Va("vaSyncSurface", STATUS_DECODING_ERROR);
    assert_eq!(made.err(), Some(wrong));
    drop((processing, decoding));
    fake.assert_over();
}

/// Nobody waits for a surface between `vaBeginPicture` and `vaEndPicture` on it.
#[test]
fn nobody_waits_inside_a_submission() {
    let (fake, display) = Fake::open();
    let mut decoding = decoder(display, 1).unwrap();
    let mut encoding = encoder(decoding.display()).unwrap();
    decode(&mut decoding, 0);
    let surface = decoding.lend(0).unwrap();
    encoding.accept(0, lent(Arc::clone(&surface))).unwrap();
    // A job to wait for, then another being submitted when the wait comes.
    encoding.encode(0, &[]).unwrap();
    let (begun, submitting) = channel();
    fake.during("begin picture", move || {
        begun.send(()).unwrap();
        std::thread::sleep(Duration::from_millis(100));
    });
    let waited = &surface;
    std::thread::scope(|scope| {
        scope.spawn(move || {
            submitting.recv().unwrap();
            waited.wait().unwrap();
        });
        encoding.encode(0, &[]).unwrap();
    });
    assert_eq!(fake.when("begin picture").len(), 3);
    drop((surface, decoding, encoding));
    fake.assert_over();
}

/// Nobody waits for a job of a context while another thread waits for one of the same context's, on
/// another surface: a driver was seen to answer that it failed.
#[test]
fn one_thread_at_a_time_waits_for_a_context_s_jobs() {
    let (fake, display) = Fake::open();
    let mut decoding = decoder(display, 2).unwrap();
    let mut processing = processor(decoding.display(), 2).unwrap();
    for slot in [0, 1] {
        decode(&mut decoding, slot);
    }
    let [first, second] = [0, 1].map(|slot| {
        let made = decoding.process(slot, (&CROP, COLOUR), &mut processing);
        made.unwrap().0
    });
    let (inside, waiting) = channel();
    fake.during("sync surface", move || {
        inside.send(()).unwrap();
        std::thread::sleep(Duration::from_millis(100));
    });
    std::thread::scope(|scope| {
        let first = &first;
        scope.spawn(move || first.wait().unwrap());
        waiting.recv().unwrap();
        second.wait().unwrap();
    });
    assert_eq!(fake.when("sync surface").len(), 4);
    drop((first, second, processing, decoding));
    fake.assert_over();
}

/// A decoder with no spare surface left waits for the pictures it made in their order, as one
/// thread at a time waits for them and the encoder takes the first first. It doesn't wait for the
/// encoder.
#[test]
fn a_decoder_waits_for_the_oldest_picture_first() {
    let (fake, display) = Fake::open();
    let mut decoding = decoder(display, 2).unwrap();
    let mut processing = processor(decoding.display(), 3).unwrap();
    let mut encoding = encoder(decoding.display()).unwrap();
    let mut make = |slot| {
        decode(&mut decoding, slot);
        let made = decoding.process(slot, (&CROP, COLOUR), &mut processing);
        made.unwrap().0
    };
    let encoded = make(0);
    encoding.accept(0, lent(Arc::clone(&encoded))).unwrap();
    encoding.encode(0, &[]).unwrap();
    let [first, second] = [make(0), make(1)];
    assert!(first.unfinished() && second.unfinished());
    let before = fake.synced().len();
    let last = make(0);
    assert_eq!(fake.synced()[before], first.id());
    assert!([&first, &second, &last].iter().all(|s| !s.unfinished()));
    assert!(encoded.unfinished());
    drop((encoded, first, second, last));
    drop((processing, encoding, decoding));
    fake.assert_over();
}

/// A thread that waits for jobs of several contexts takes them in one order, whatever order the
/// jobs came in, so that no two threads each hold what the other waits for.
#[test]
fn contexts_are_waited_for_in_one_order() {
    let (_, display) = Fake::open();
    let display = Arc::new(display);
    let mut contexts = [(), ()].map(|()| {
        let config = context::Config::new(&display, (0, 0), &mut []).unwrap();
        Context::new(config, SIZE, 0, &[]).unwrap()
    });
    contexts.sort_by_key(Arc::as_ptr);
    let [first, last] = &contexts;
    for order in [[first, last], [last, first]].map(|o| o.map(Arc::clone)) {
        std::thread::scope(|scope| {
            let other = context::waiting(std::slice::from_ref(first), || {
                let other = scope.spawn(move || context::waiting(&order, || ()));
                std::thread::sleep(Duration::from_millis(50));
                // It holds the last no more than the first.
                let (done, free) = channel();
                let last = std::slice::from_ref(last);
                scope.spawn(move || context::waiting(last, || done.send(()).unwrap()));
                free.recv_timeout(Duration::from_secs(5)).unwrap();
                other
            });
            other.join().unwrap();
        });
    }
}

/// Pictures are waited for in the order they were made, also once their surfaces are used again.
#[test]
fn surfaces_used_again_are_waited_for_in_their_new_order() {
    let (fake, display) = Fake::open();
    let mut decoding = decoder(display, 3).unwrap();
    let mut processing = processor(decoding.display(), 1).unwrap();
    let mut make = |slot| {
        decode(&mut decoding, slot);
        let made = decoding.process(slot, (&CROP, COLOUR), &mut processing);
        made.unwrap().0
    };
    let (first, second) = (make(0), make(1));
    first.wait().unwrap();
    let again = first.id();
    drop(first);
    let third = make(0);
    assert_eq!(third.id(), again);
    let before = fake.synced().len();
    processing.settle();
    let made = [second.id(), third.id()];
    let waited = fake.synced().split_off(before);
    let waited: Vec<_> = waited.into_iter().filter(|s| made.contains(s)).collect();
    assert_eq!(waited, made);
}

/// An encoder keeps the surfaces of processing sessions opened over and over until its context is
/// gone, and refuses more than so many.
#[test]
fn sessions_opened_over_and_over_are_kept_up_to_a_limit() {
    let (fake, display) = Fake::open();
    let mut decoding = decoder(display, 2).unwrap();
    let mut encoding = encoder(decoding.display()).unwrap();
    let mut refused = None;
    for n in 0..400 {
        let mut processing = processor(decoding.display(), 1).unwrap();
        decode(&mut decoding, 0);
        let (made, _) = (decoding.process(0, (&CROP, COLOUR), &mut processing)).unwrap();
        encoding.accept(n % 2, lent(made)).unwrap();
        if let Err(e) = encoding.encode(n % 2, &[]) {
            refused = Some((n, e));
            break;
        }
        if n > 0 {
            read(&mut encoding, (n - 1) % 2).unwrap();
        }
    }
    let (n, e) = refused.unwrap();
    // Besides its own three.
    assert_eq!(n, 253);
    let what = "using more surfaces than a context keeps";
    assert_eq!(e, EncodeError::Va(what, ffi::STATUS_ALLOCATION_FAILED));
    assert!(fake.left()[1] < 270, "{:?}", fake.left());
    drop((encoding, decoding));
    fake.assert_over();
}
