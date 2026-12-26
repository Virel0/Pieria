//! What a decoder keeps with each picture until it's put out, on a fake driver (`sys::fake`).

use pieria_gpu::decode::Codec;

use super::*;
use crate::ffi::vpp::siting;
use crate::ffi::{FOURCC_NV12, rt_format};
use crate::sys::{Display, Setup, fake::Fake};

const FORMAT: Format = Format {
    codec: Codec::H264,
    profile_idc: 100,
    level_idc: 10,
    bit_depth: 8,
    coded_extent: [64, 48],
    crop: [0, 0, 64, 48],
    interlaced: false,
    slots: 3,
    references: 2,
};

/// A picture of a sequence that says `colour`, or doesn't.
struct Job {
    slot: u8,
    colour: Option<(u8, bool)>,
}

impl Picture for Job {
    fn format(&self) -> &Format {
        &FORMAT
    }

    fn slot(&self) -> u8 {
        self.slot
    }

    fn profiles(_: &Format) -> Result<&'static [i32], DecodeError> {
        Ok(&[0])
    }

    fn submit(&self, _: &mut Session, _: &[bool]) -> Result<Submitted, DecodeError> {
        Ok(Submitted::Decoded)
    }

    fn colour(&self) -> Option<(u8, bool)> {
        self.colour
    }
}

/// A session opened for [`FORMAT`] on `display`, as a decoder has one.
fn opened(display: Display) -> Opened {
    let limits = Limits::default();
    let setup = Setup {
        profile: 0,
        rt_format: rt_format::YUV420,
        fourcc: FOURCC_NV12,
        extent: FORMAT.coded_extent,
        slots: 3,
        spare: 0,
        progressive: true,
    };
    Opened {
        session: Session::open(display, setup, &limits).unwrap(),
        name: String::new(),
        format: FORMAT,
        slot_formats: vec![FORMAT; 3],
        slot_maps: vec![None; 3],
        slot_colours: vec![None; 3],
        filled: vec![false; 3],
        holds: vec![false; 3],
        dropped: 0,
        frame: Vec::new(),
        limits,
    }
}

/// Pictures of one sequence put out after the first of the next is decoded, as reordered ones are,
/// are processed in their own sequence's colour, whatever the decoder was told of the next's.
#[test]
fn pictures_are_processed_in_their_own_sequence_s_colour() {
    let (fake, display) = Fake::open();
    let mut opened = opened(display);
    let wanted = |chroma_location, full_range| Process {
        size: Some([32, 24]),
        bit_depth: None,
        chroma_location,
        full_range,
    };
    let mut processor = Processor::new(wanted(0, false));
    let pictures = [Some((0, false)), Some((2, true)), None];
    for (slot, colour) in (0..).zip(pictures) {
        opened.decode(&Job { slot, colour }).unwrap();
    }
    processor.set(wanted(1, true));
    for slot in 0..3 {
        // Lent, as the fake driver has no images to read one out through.
        let mut lending = Lending {
            spare: 1,
            to: Box::new(drop),
        };
        let to = To {
            read: true,
            lending: Some(&mut lending),
            processor: Some(&mut processor),
        };
        opened
            .output(slot, (i32::from(slot), None), to, &mut |_| Ok(()))
            .unwrap();
    }
    let (reduced, full) = (1, 2);
    let want = [
        (siting::LEFT | siting::MIDDLE, reduced),
        (siting::LEFT | siting::TOP, full),
        // Of a sequence that doesn't say: as the decoder was told.
        (siting::CENTER | siting::MIDDLE, full),
    ];
    // A picture's edges are jobs of their own, in its colour.
    let mut got = fake.colours();
    got.dedup();
    assert_eq!(got, want);
    drop((processor, opened));
    fake.assert_over();
}

/// A decoder that starts over, as VP9's and MPEG-2's do for a sequence the session can't hold, opens
/// another display. Its pictures are processed there, though they come out at the size asked for
/// before: a driver knows its own display's surfaces alone.
#[test]
fn pictures_are_processed_on_the_display_they_are_on() {
    let mut processor = Processor::new(Process {
        size: Some([32, 32]),
        ..Process::default()
    });
    let crop = Crop {
        origin: [0, 0],
        size: [64, 48],
        bytes: 1,
    };
    let mut lent = Vec::new();
    let fakes = [(), ()].map(|()| {
        let (fake, display) = Fake::open();
        let mut opened = opened(display);
        for slot in [0, 1] {
            opened.decode(&Job { slot, colour: None }).unwrap();
            let limits = opened.limits;
            let at = (usize::from(slot), &crop, None);
            let made = processor.run(&mut opened.session, at, (2, &limits));
            lent.push(made.unwrap());
        }
        assert_eq!(fake.colours().len(), 2);
        fake
    });
    drop((lent, processor));
    fakes.iter().for_each(|fake| fake.assert_over());
}
