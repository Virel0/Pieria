//! What a GPU encoder's stream and its container are made to say of the pictures.

use std::sync::{Arc, Mutex};

use pieria_headers::h264::parse_sequence;

use super::*;
use crate::transcode::setup::Described;
use crate::transcode::units::ParameterSets;

/// What an output was told of the pictures, and the sets each part came with.
#[derive(Default, Clone)]
struct Told(Arc<Mutex<(Option<Described>, Vec<ParameterSets>)>>);

impl Output for Told {
    fn set_streams(&mut self, _: VideoSetup, _: Option<AudioSetup>) {}
    fn set_described(&mut self, described: Described) {
        self.0.lock().unwrap().0 = Some(described);
    }
    fn write(&mut self, _: &Segment<'_>, sets: &ParameterSets) -> Result<(), Failure> {
        self.0.lock().unwrap().1.push(sets.clone());
        Ok(())
    }
    fn finish(self: Box<Self>) -> Result<(), Failure> {
        Ok(())
    }
}

#[test]
fn a_gpu_encoders_stream_and_its_container_are_told_what_the_pictures_are() {
    let args = "in.mkv out.mp4 --video 0 --codec h264 --format mp4".split(' ');
    let args: Vec<std::ffi::OsString> = args.map(Into::into).collect();
    let options = crate::transcode::options::options(&args).unwrap();
    let (told, written) = <(Told, std::sync::atomic::AtomicBool)>::default();
    let encoding = Encoding {
        aspect: None,
        wanted: options.encoder,
        frame_rate: [25, 1],
        gop: 2,
        colour: None,
        last: None,
        cut: None,
        output: Box::new(crate::transcode::output::Noted {
            output: Box::new(told.clone()),
            written: &written,
        }),
        audio: None,
        settled: None,
        expected: (SIZE, 8),
    };
    let shape = encoding.shape((SIZE, 8));
    let described = Described {
        colour: Some([9, 18, 9]),
        full_range: true,
        content_light: Some([1_000, 400]),
        ..Described::default()
    };
    let mut fake = Fake {
        sets: parameter_sets(),
        size: BYTES,
        gop: 2,
        calls: Vec::new(),
    };
    let mut pictures = pictures(0, 5, &[0], 0).into_iter();
    let first = pictures.next().unwrap();
    let (send, receive) = mpsc::channel();
    for p in pictures {
        send.send(Fed::Picture(p)).unwrap();
    }
    send.send(Fed::End).unwrap();
    let (back, _returned) = mpsc::channel();
    let given = (first, (&shape, described));
    encode_all(&mut fake, given, encoding, &receive, &back).unwrap();
    let (container, parts) = &*told.0.lock().unwrap();
    assert_eq!(*container, Some(described));
    assert_eq!(parts.len(), 3);
    for sets in parts {
        let sps = parse_sequence(sets.sps.as_ref().unwrap(), &Limits::default()).unwrap();
        let colour = sps.vui.unwrap().colour.unwrap();
        let codes = [colour.primaries, colour.transfer, colour.matrix];
        assert_eq!((codes, colour.full_range), ([9, 18, 9], true));
    }
}
