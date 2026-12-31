use std::sync::atomic::AtomicBool;
use std::sync::{OnceLock, RwLock};

use pieria_core::{Limits, Threads};

use super::{Flow, Hand, strips};
use crate::cdf::Cdfs;
use crate::encoder::apart::Apart;
use crate::encoder::tiled::Coding;
use crate::encoder::{Encoder, Picture, Settings};
use crate::plane::Plane;
use crate::preset::Preset;
use crate::tools::Filters;

#[test]
fn a_row_whose_blocks_cannot_be_gathered_lets_the_row_after_go() {
    let settings = Settings {
        width: 64,
        height: 128,
        bit_depth: 8,
        quantizer: 100,
    };
    let encoder = Encoder::new(settings, &Limits::default())
        .unwrap()
        .with_preset(Preset::new(5))
        .with_threads(Threads::new(2));
    let (y, chroma) = (vec![100; 64 * 128], vec![100; 32 * 64]);
    let picture = Picture {
        y: &y,
        u: &chroma,
        v: &chroma,
    };
    let planes = [64, 32, 32].map(|w| Plane::new(w, 2 * w, 100));
    let (frame, filters) = (encoder.bare_frame(100), Filters::default());
    let cdfs = Cdfs::new(100);
    let flow = Flow {
        frame: &frame,
        source: encoder.source(&picture).unwrap(),
        apart: Apart {
            forward: &encoder.forward,
            coefficients: true,
            reference: &encoder.reference(&planes).unwrap(),
            effort: encoder.preset.effort(),
        },
        coding: Coding {
            frame: &frame,
            layout: &encoder.layout,
            filters: &filters,
            cdfs: &cdfs,
            bound: encoder.bound(),
            chroma_delta: 0,
            inter: true,
            carried: false,
            threads: 2,
        },
    };
    let mut recon = planes.clone();
    // No superblock is searched, so no row has blocks to find symbols of.
    let hand = Hand {
        flow: &flow,
        tiles: flow.coding.tiles(),
        size: (2, 1),
        scouts: (0..2).map(|_| OnceLock::new()).collect(),
        cells: (0..2).map(|_| RwLock::new(None)).collect(),
        recon: strips(&mut recon),
        passed: Vec::new(),
        filters: None,
        places: Cdfs::places(),
        invalid: AtomicBool::new(false),
    };
    assert!(hand.find(0, 0).is_none());
    // Another thread may have the second row in hand, waiting for the first.
    assert!(hand.tiles[0].abandoned(0));
}

#[test]
fn work_runs_on_as_many_threads_as_asked_each_waited_for() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    for count in [0, 1, 2, 3, 7, 16] {
        let (ran, threads) = (AtomicUsize::new(0), std::sync::Mutex::new(Vec::new()));
        let work = || {
            ran.fetch_add(1, Ordering::Relaxed);
            threads.lock().ok()?.push(std::thread::current().id());
            // One that stops short stops only itself.
            (ran.load(Ordering::Relaxed) % 2 == 0).then_some(())
        };
        std::thread::scope(|scope| super::start(scope, &work, count));
        // All have ended by now, each on a thread of its own, this one among them.
        let mut threads = threads.into_inner().unwrap();
        assert_eq!((ran.into_inner(), threads.len()), (count, count));
        assert_eq!(threads.contains(&std::thread::current().id()), count > 0);
        threads.sort_by_key(|id| format!("{id:?}"));
        threads.dedup();
        assert_eq!(threads.len(), count);
    }
}
