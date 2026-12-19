//! The wavefront's rule for when a superblock may start, with a row's progress set by hand.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use pieria_core::Limits;

use super::{Wave, new_edges};
use crate::forward::Forward;
use crate::frame::{SB4, TileRect};
use crate::{Encoder, Picture, Preset, Settings};

#[test]
fn a_superblock_waits_for_the_one_above_and_to_its_right() {
    // A frame of one tile, four superblocks across and two down. Its second row goes
    // through its superblocks while the first is said to have finished none, two,
    // three and all of its own: a superblock starts once the row above has finished
    // the one past it, or its last.
    let settings = Settings {
        width: 256,
        height: 128,
        bit_depth: 8,
        quantizer: 100,
    };
    let (y, c) = (vec![128u16; 256 * 128], vec![128u16; 128 * 64]);
    let picture = Picture {
        y: &y,
        u: &c,
        v: &c,
    };
    let encoder = Encoder::new(settings, &Limits::default()).unwrap();
    let frame = encoder.frame(&picture, 100).unwrap();
    let forward = Forward::new();
    let wave = Wave {
        frame: &frame,
        forward: &forward,
        coefficients: true,
        reference: None,
        effort: Preset::SLOWEST.effort(),
    };
    let tile = TileRect::whole(frame.mi_cols, frame.mi_rows);
    let edges = new_edges(tile);
    let started = Mutex::new(0usize);
    // How many superblocks the second row has started, once it has started `at_least`
    // and a moment more has passed, in which it would have started another if it could.
    let settled = |at_least: usize| {
        let limit = Instant::now() + Duration::from_secs(20);
        while *started.lock().unwrap() < at_least && Instant::now() < limit {
            std::thread::sleep(Duration::from_millis(2));
        }
        std::thread::sleep(Duration::from_millis(60));
        *started.lock().unwrap()
    };
    let finish = |done: usize| {
        edges[0].0.lock().unwrap().done = done;
        edges[0].1.notify_all();
    };
    let seen = std::thread::scope(|scope| {
        scope.spawn(|| {
            let band = wave.frame.band(tile, SB4);
            wave.row_with(tile, SB4, &edges, band, |_, _| {
                *started.lock().unwrap() += 1;
            });
        });
        let mut seen = vec![settled(0)];
        for (done, at_least) in [(1, 0), (2, 1), (3, 2), (4, 4)] {
            finish(done);
            seen.push(settled(at_least));
        }
        seen
    });
    assert_eq!(seen, [0, 0, 1, 2, 4]);
}
