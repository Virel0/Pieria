//! A hybrid WavPack file decodes with the correction file its source gives as its companion,
//! and without one where the source gives none, as `pieria-wavpack` decodes them.

#![allow(clippy::unwrap_used, reason = "a test stops at the first surprise")]

use std::io;
use std::ops::ControlFlow;

use pieria_audio::{Audio, each_block, each_block_threaded};
use pieria_core::{Limits, Source, Threads};

/// A file's bytes and, where given, its correction file's.
struct WithCompanion {
    file: Vec<u8>,
    companion: Option<Vec<u8>>,
}

impl Source for WithCompanion {
    fn size(&self) -> Option<u64> {
        self.file.size()
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
        self.file.read_at(offset, buf)
    }

    fn companion(&self) -> Option<&(dyn Source + Sync)> {
        self.companion.as_ref().map(|c| c as &(dyn Source + Sync))
    }
}

fn read(name: &str) -> Vec<u8> {
    let folder = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../pieria-wavpack/tests/files/"
    );
    std::fs::read(format!("{folder}{name}")).unwrap()
}

/// Every sample `pieria-audio` decodes from `source`, interleaved per block, on `threads`.
fn audio(source: &WithCompanion, threads: usize) -> Vec<i32> {
    let mut out = Vec::new();
    let mut take = |audio: &Audio<'_>, _: &[u32]| {
        let Audio::Int(block) = audio else {
            return Ok(ControlFlow::Break(()));
        };
        out.extend_from_slice(block.samples);
        Ok(ControlFlow::Continue(()))
    };
    if threads == 1 {
        each_block(source, None, &Limits::default(), &mut take).unwrap();
    } else {
        each_block_threaded(
            source,
            None,
            &Limits::default(),
            Threads::new(threads),
            &mut take,
        )
        .unwrap();
    }
    out
}

/// The same, from `pieria-wavpack`.
fn wavpack(file: &[u8], correction: Option<&Vec<u8>>) -> Vec<i32> {
    let mut out = Vec::new();
    let correction = correction.map(|c| c as &(dyn Source + Sync));
    pieria_wavpack::each_frame_corrected(file, correction, &Limits::default(), |frame| {
        if let pieria_wavpack::Samples::Int(block) = frame.samples {
            out.extend_from_slice(block.samples);
        }
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    out
}

#[test]
fn a_hybrid_file_decodes_with_its_companion_as_its_correction_file() {
    let (wv, wvc) = (read("hybrid-stereo16.wv"), read("hybrid-stereo16.wvc"));
    let lossless = wavpack(&wv, Some(&wvc));
    let lossy = wavpack(&wv, None);
    assert_ne!(lossless, lossy);
    let with = WithCompanion {
        file: wv.clone(),
        companion: Some(wvc),
    };
    let without = WithCompanion {
        file: wv,
        companion: None,
    };
    for threads in [1, 3] {
        assert_eq!(audio(&with, threads), lossless);
        assert_eq!(audio(&without, threads), lossy);
    }
}
