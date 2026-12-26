//! Pictures lent and processed on a GPU. Run as `tests/gpu.rs` says.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::rc::Rc;

use pieria_bits::crc32_ieee;
use pieria_gpu::encode::{RateControl, Settings};
use pieria_headers::nal::annex_b;

use super::*;
use crate::encode::{self, Given};
use crate::{Process, Vaapi};

fn file(name: &str) -> Vec<u8> {
    let crates = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let own = crates.join("tests/files").join(name);
    let gpu = crates.join("../pieria-gpu/tests/files").join(name);
    std::fs::read(own).or_else(|_| std::fs::read(gpu)).unwrap()
}

/// What came of a picture, as [`lent`] gives it.
type Seen = (u32, bool);

/// Decodes the H.265 stream `name`, processed as `process` says, its pictures lent and held
/// `held` at a time: of each, the CRC-32 of its samples and whether it was lent.
fn lent(name: &str, process: Option<Process>, held: usize) -> Vec<Seen> {
    let limits = Limits::default();
    let vaapi = Vaapi::open().unwrap();
    let mut decoder = vaapi.hevc_decoder(None, &limits);
    let (seen, holding) = (Rc::default(), RefCell::new(VecDeque::new()));
    if let Some(process) = process {
        decoder.set_process(process);
    }
    let taken: Rc<RefCell<Vec<Seen>>> = Rc::clone(&seen);
    let to = move |mut picture: Picture| {
        let mut data = Vec::new();
        picture.read(&limits, &mut data).unwrap();
        taken.borrow_mut().push((crc32_ieee(&data), true));
        let mut holding = holding.borrow_mut();
        holding.push_back(picture);
        if holding.len() > held {
            holding.pop_front();
        }
    };
    decoder.set_lending(held + 1, Box::new(to));
    let mut sink = |frame: &pieria_gpu::decode::Frame<'_>| {
        if !frame.data.is_empty() {
            seen.borrow_mut().push((crc32_ieee(frame.data), false));
        }
        Ok(())
    };
    for nal in annex_b(&file(name)) {
        decoder.push(nal, &mut sink).unwrap();
    }
    decoder.finish(&mut sink).unwrap();
    drop(decoder);
    seen.take()
}

fn expected(name: &str) -> Vec<u32> {
    let text = String::from_utf8(file(name)).unwrap();
    text.lines()
        .map(|l| u32::from_str_radix(l, 16).unwrap())
        .collect()
}

/// Lent pictures are the decoder's, whichever surfaces it moves on to.
#[test]
#[ignore = "needs a GPU whose VA-API driver decodes H.265"]
fn lends_every_picture_as_the_decoder_reads_it() {
    let got = lent("hevc-rows-176x136.h265", None, 3);
    let crcs: Vec<u32> = got.iter().map(|g| g.0).collect();
    assert_eq!(crcs, expected("hevc-rows-176x136.crc"));
    assert!(got.iter().all(|g| g.1), "{got:?}");
}

/// Processed pictures come out alike however many are held, lent all the same; one kept at its
/// size and depth is the decoder's.
#[test]
#[ignore = "needs a GPU whose VA-API driver decodes H.265 Main 10 and processes video"]
fn processes_every_picture_alike_however_many_are_held() {
    let small = Process {
        size: Some([90, 72]),
        bit_depth: Some(8),
        ..Process::default()
    };
    let got = lent("hevc-main10-176x144.h265", Some(small), 0);
    assert_eq!(got.len(), expected("hevc-main10-176x144.crc").len());
    assert!(got.iter().all(|g| g.1), "{got:?}");
    for held in [3, 7] {
        assert_eq!(lent("hevc-main10-176x144.h265", Some(small), held), got);
    }
    let same = lent("hevc-rows-176x136.h265", Some(Process::default()), 3);
    let crcs: Vec<u32> = same.iter().map(|g| g.0).collect();
    assert_eq!(crcs, expected("hevc-rows-176x136.crc"));
}

/// Decodes with pictures made at two sizes by turns, as [`lent`] does, but reads a picture only once
/// `held` more were made: the CRC-32 of each.
fn made_at_two_sizes(held: usize) -> Vec<u32> {
    let limits = Limits {
        max_allocation: 1 << 28,
        ..Limits::default()
    };
    let vaapi = Vaapi::open().unwrap();
    let mut decoder = vaapi.hevc_decoder(None, &limits);
    let holding: Rc<RefCell<VecDeque<Picture>>> = Rc::default();
    let to = Rc::clone(&holding);
    // Enough for every picture, as several may come at once.
    decoder.set_lending(12, Box::new(move |p| to.borrow_mut().push_back(p)));
    let mut crcs = Vec::new();
    let mut read = |mut picture: Picture| {
        let mut data = Vec::new();
        picture.read(&limits, &mut data).unwrap();
        crcs.push(crc32_ieee(&data));
    };
    for (n, nal) in annex_b(&file("hevc-main10-176x144.h265"))
        .iter()
        .enumerate()
    {
        // Large, so that jobs are still running when the next picture ends their session.
        decoder.set_process(Process {
            size: Some([if n % 2 == 0 { 3840 } else { 3200 }, 2160]),
            bit_depth: Some(8),
            ..Process::default()
        });
        decoder.push(nal, &mut |_| Ok(())).unwrap();
        while holding.borrow().len() > held {
            read(holding.borrow_mut().pop_front().unwrap());
        }
    }
    decoder.finish(&mut |_| Ok(())).unwrap();
    // The last pictures outlive their decoder.
    drop(decoder);
    holding.take().into_iter().for_each(&mut read);
    crcs
}

/// A processing session's context goes only once its jobs are done, those of pictures lent too.
#[test]
#[ignore = "needs a GPU whose VA-API driver decodes H.265 Main 10 and processes video"]
fn pictures_lent_outlive_the_session_that_made_them() {
    let want = made_at_two_sizes(0);
    assert_eq!(want.len(), expected("hevc-main10-176x144.crc").len());
    for _ in 0..5 {
        assert_eq!(made_at_two_sizes(4), want);
    }
}

/// An encoder that stops part way, its input failing or panicking with pictures in flight, takes
/// nothing from under the driver, nor from pictures it never got.
#[test]
#[ignore = "needs a GPU whose VA-API driver decodes H.265 Main 10, processes video and encodes H.264"]
fn an_encoder_that_stops_part_way_leaves_other_pictures_whole() {
    let limits = Limits::default();
    let vaapi = Vaapi::open().unwrap();
    let mut first = None;
    for (stops_at, panics) in [(99, false), (1, false), (2, false), (3, false), (2, true)] {
        let mut decoder = vaapi.hevc_decoder(None, &limits);
        decoder.set_process(Process {
            size: Some([1920, 1080]),
            bit_depth: Some(8),
            ..Process::default()
        });
        let pictures: Rc<RefCell<VecDeque<Picture>>> = Rc::default();
        let to = Rc::clone(&pictures);
        decoder.set_lending(12, Box::new(move |p| to.borrow_mut().push_back(p)));
        for nal in annex_b(&file("hevc-main10-176x144.h265")) {
            decoder.push(nal, &mut |_| Ok(())).unwrap();
        }
        decoder.finish(&mut |_| Ok(())).unwrap();
        drop(decoder);
        let mut pictures = pictures.take();
        let mut last = pictures.pop_back().unwrap();
        let settings = Settings {
            width: 1920,
            height: 1080,
            frame_rate: [25, 1],
            rate_control: RateControl::ConstantQp(23),
            quality_level: 0,
            sample_aspect_ratio: None,
            gop: 100,
        };
        let mut encoder =
            encode::open_beside(encode::Codec::H264, (None, &last), &settings, &limits).unwrap();
        let mut given = 0;
        let mut next = |_: &mut Vec<u8>| {
            given += 1;
            assert!(!panics || given <= stops_at, "a test's");
            if given > stops_at {
                return Err(std::io::Error::other("a test's"));
            }
            Ok(pictures
                .pop_front()
                .map_or(Given::from(false), Given::Picture))
        };
        let encoded = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
            encoder.encode_segment_from(&mut next, &mut Vec::new())
        }));
        assert_eq!(encoded.is_ok_and(|e| e.is_ok()), stops_at == 99);
        let mut data = Vec::new();
        last.read(&limits, &mut data).unwrap();
        assert_eq!(crc32_ieee(&data), *first.get_or_insert(crc32_ieee(&data)));
    }
}

/// Nobody waits for a surface while an encoder has claimed it, as a driver may fail the wait.
#[test]
#[ignore = "needs a GPU whose VA-API driver decodes H.265"]
fn waits_for_no_surface_that_is_claimed() {
    let limits = Limits::default();
    let vaapi = Vaapi::open().unwrap();
    let mut decoder = vaapi.hevc_decoder(None, &limits);
    let first = Rc::new(RefCell::new(None));
    let to = Rc::clone(&first);
    decoder.set_lending(
        1,
        Box::new(move |picture| {
            to.borrow_mut().get_or_insert(picture);
        }),
    );
    for nal in annex_b(&file("hevc-rows-176x136.h265")) {
        decoder.push(nal, &mut |_| Ok(())).unwrap();
    }
    let mut picture = first.take().unwrap();
    let surface = Arc::clone(&picture.surface);
    let claim = surface.claim();
    std::thread::scope(|scope| {
        let waiting = scope.spawn(|| picture.wait());
        std::thread::sleep(std::time::Duration::from_millis(200));
        assert!(!waiting.is_finished());
        drop(claim);
        waiting.join().unwrap().unwrap();
    });
}
