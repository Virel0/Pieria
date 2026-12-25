//! Pictures lent and processed on a GPU. Run as `tests/gpu.rs` says.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::rc::Rc;

use pieria_bits::crc32_ieee;
use pieria_headers::nal::annex_b;

use super::*;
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
