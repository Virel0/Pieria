use std::path::Path;
use std::sync::mpsc;
use std::time::Duration;

use pieria_core::{Error, Limits, Threads};
use pieria_headers::av1::temporal_units;

use super::decode_threaded;
use crate::craft::{Config, craft};
use crate::decoder::Stored;
use crate::decoder::setup::Read;
use crate::error::DecodeError;
use crate::{Decoder, Frame, Stats};

/// The sizes crafted streams take in turn: of one superblock, and of several tiles.
const SIZES: [[usize; 2]; 4] = [[64, 64], [200, 136], [33, 17], [256, 128]];

/// The temporal units of the committed streams, with each stream's name.
fn committed() -> Vec<(String, Vec<Vec<u8>>)> {
    let dir = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/files"));
    let paths = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().path());
    let streams = paths.filter(|p| p.extension().is_some_and(|e| e == "obu"));
    streams
        .map(|path| {
            let data = std::fs::read(&path).unwrap();
            let units = temporal_units(&data, &Limits::default()).unwrap();
            let units = units.into_iter().map(<[u8]>::to_vec).collect();
            (path.display().to_string(), units)
        })
        .collect()
}

/// What decoding gave: each frame's size and samples, how it ended, and the stats then.
type Outcome = (Vec<([u32; 2], Vec<u8>)>, Result<(), DecodeError>, Stats);

/// Decodes `units` on `threads` threads, `before` having the decoder before each of them.
fn decode(units: &[Vec<u8>], threads: usize, before: impl Fn(&mut Decoder, usize)) -> Outcome {
    let body = |d: &mut Decoder| {
        let mut frames = Vec::new();
        let mut sink = |f: &Frame<'_>| {
            frames.push((f.size, f.data.to_vec()));
            Ok(())
        };
        let mut result = Ok(());
        for (i, unit) in units.iter().enumerate() {
            before(d, i);
            result = result.and_then(|()| d.push(unit, &mut sink));
        }
        result = result.and_then(|()| d.finish(&mut sink));
        (frames, result, d.stats())
    };
    decode_threaded(Threads::new(threads), Limits::default(), body).unwrap()
}

#[test]
fn crafted_streams_are_the_same_on_every_thread_count() {
    for seed in 0..32 {
        let config = Config::random(seed, SIZES[seed as usize % SIZES.len()]);
        let crafted = craft(&config);
        let one = decode(&crafted.units, 1, |_, _| {});
        assert_eq!(one.0, crafted.frames, "seed {seed}: {config:?}");
        for threads in [2, 3, 5, 8, 16] {
            let many = decode(&crafted.units, threads, |_, _| {});
            assert!(many == one, "seed {seed}, {threads} threads: {config:?}");
        }
    }
}

#[test]
fn damaged_streams_whose_frames_change_size_are_the_same_on_every_thread_count() {
    let mut damaged_tiles = 0;
    for seed in 0..48 {
        let config = Config {
            sizes: true,
            ..Config::random(seed, SIZES[seed as usize % SIZES.len()])
        };
        let mut units = craft(&config).units;
        for unit in &mut units {
            // Within the tiles, which are most of a unit.
            for at in (unit.len() / 2..unit.len()).step_by(11) {
                unit[at] ^= 0x55;
            }
        }
        let one = decode(&units, 1, |_, _| {});
        damaged_tiles += one.2.damaged_tiles;
        for threads in [2, 5] {
            let many = decode(&units, threads, |_, _| {});
            assert!(many == one, "seed {seed}, {threads} threads: {config:?}");
        }
    }
    assert!(damaged_tiles > 60, "{damaged_tiles}");
}

#[test]
fn frames_whose_references_are_missing_are_the_same_on_every_thread_count() {
    let mut missing = 0;
    for (name, units) in committed() {
        // From one unit on the decoder holds only every other frame it should.
        for gap in 1..3 {
            let forget = |d: &mut Decoder, unit: usize| {
                if unit == gap {
                    d.slots.iter_mut().step_by(2).for_each(|slot| *slot = None);
                }
            };
            let one = decode(&units, 1, forget);
            missing += one.2.missing_references;
            for threads in [2, 3, 5, 8, 16] {
                let many = decode(&units, threads, forget);
                assert!(many == one, "{name}, {threads} threads, from unit {gap}");
            }
        }
    }
    assert!(missing > 50, "{missing}");
}

#[test]
fn workers_that_all_stop_end_the_decode_rather_than_hang_it() {
    // Every worker panics on its first tile: the frames with the queue must be given up, or
    // handing them on waits for them forever.
    let mut tried = 0;
    for (name, units) in committed() {
        for threads in 2..=6 {
            let units = units.clone();
            let ended = within_30_seconds(&format!("{name}, {threads} threads"), move || {
                decode_threaded(Threads::new(threads), Limits::default(), |d| {
                    d.panic_jobs = true;
                    let mut sink = |_: &Frame<'_>| Ok(());
                    for unit in &units {
                        d.push(unit, &mut sink)?;
                    }
                    d.finish(&mut sink)
                })
            });
            let thread = Err(DecodeError::Stream(Error::Thread));
            assert_eq!(ended, Ok(thread), "{name}, {threads} threads");
            tried += 1;
        }
    }
    assert!(tried >= 115, "{tried}");
}

/// What `run` gives, on a thread of its own, which must end soon.
fn within_30_seconds<R: Send + 'static>(what: &str, run: impl FnOnce() -> R + Send + 'static) -> R {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || tx.send(run()));
    rx.recv_timeout(Duration::from_secs(30))
        .unwrap_or_else(|_| panic!("{what}: hangs"))
}

#[test]
fn a_decoder_kept_past_its_threads_gives_an_error() {
    let (_, units) = committed().swap_remove(0);
    let ended = within_30_seconds("a decoder taken out", move || {
        let mut kept = Decoder::new(&Limits::default());
        decode_threaded(Threads::new(3), Limits::default(), |d| {
            std::mem::swap(d, &mut kept);
        })
        .unwrap();
        let mut sink = |_: &Frame<'_>| Ok(());
        kept.push(&units[0], &mut sink)
    });
    assert_eq!(ended, Err(DecodeError::Stream(Error::Thread)));
}

#[test]
fn a_body_that_panics_stops_the_workers() {
    let (_, units) = committed().swap_remove(0);
    let ended = within_30_seconds("a body that panics", move || {
        std::panic::catch_unwind(|| {
            let _ = decode_threaded(Threads::new(3), Limits::default(), |d| {
                let _ = d.push(&units[0], &mut |_: &Frame<'_>| Ok(()));
                panic!("the caller's own");
            });
        })
    });
    assert!(ended.is_err());
}

#[test]
fn takes_a_worker_more_than_the_processors_up_to_12() {
    let counts: Vec<usize> = [0, 1, 2, 3, 4, 5, 8, 11, 12, 13, 64, usize::MAX]
        .map(|n| super::workers_for(n).get())
        .into();
    assert_eq!(counts, [1, 1, 3, 4, 5, 6, 9, 12, 12, 12, 12, 12]);
}

#[test]
fn no_prediction_reads_a_line_it_did_not_wait_for() {
    // On one thread, where every line is there: each reader is given those it waited for alone.
    let only_first = |d: &mut Decoder, _| d.only_first = true;
    for (name, units) in committed() {
        let same = decode(&units, 1, only_first) == decode(&units, 1, |_, _| {});
        assert!(same, "{name}");
    }
    for seed in 0..64 {
        let config = Config {
            inter: true,
            ..Config::random(seed, SIZES[seed as usize % SIZES.len()])
        };
        let crafted = craft(&config);
        let waited = decode(&crafted.units, 1, only_first);
        assert!(waited.0 == crafted.frames, "seed {seed}: {config:?}");
    }
}

#[test]
fn frames_of_more_lines_than_a_band_of_their_grid_are_the_same_on_threads() {
    for seed in 0..12 {
        let mut config = Config::random(seed, [40, 600]);
        config.seq.cdef = true;
        let crafted = craft(&config);
        let many = decode(&crafted.units, 2, |_, _| {});
        assert!(many.0 == crafted.frames, "seed {seed}: {config:?}");
    }
}

/// Streams of intra block copies in frames of several tiles, by their seed, and what changes
/// them: every so many bytes one takes this mask. In each a vector then points into another
/// tile, at a row further down than its own: they were found by painting the tiles abreast,
/// which gave other samples.
const COPIED: [(u64, usize, u8); 12] = [
    (46, 41, 0xFF),
    (54, 400, 0x55),
    (55, 400, 0x11),
    (90, 400, 0x55),
    (90, 1500, 0x55),
    (102, 97, 0x11),
    (102, 400, 0xFF),
    (107, 41, 0xFF),
    (109, 97, 0x55),
    (117, 97, 0x55),
    (118, 400, 0x11),
    (118, 1500, 0x11),
];

#[test]
fn blocks_copied_from_other_tiles_are_the_same_on_threads() {
    for (seed, step, mask) in COPIED {
        let mut config = Config {
            inter: false,
            intrabc: true,
            tiles_log2: 2,
            ..Config::random(seed, [256, 192])
        };
        (config.seq.screen_content, config.seq.superres) = (1, false);
        config.seq.layers = false;
        let mut units = craft(&config).units;
        for unit in &mut units {
            for at in (unit.len() / 3..unit.len()).step_by(step) {
                unit[at] ^= mask;
            }
        }
        let one = decode(&units, 1, |_, _| {});
        assert!(one.2.untidy_tiles > 0, "seed {seed}");
        let many = decode(&units, 2, |_, _| {});
        assert!(many == one, "seed {seed}: {config:?}");
    }
}

#[test]
fn a_sink_that_fails_leaves_the_stats_of_one_thread_where_references_are_missing() {
    let mut missing = 0;
    for (name, units) in committed() {
        for fail_at in 1..4 {
            let run = |threads: usize| {
                let body = |d: &mut Decoder| {
                    let mut left = fail_at;
                    let mut sink = |_: &Frame<'_>| {
                        left -= 1;
                        let full = std::io::Error::from(std::io::ErrorKind::StorageFull);
                        if left == 0 { Err(full) } else { Ok(()) }
                    };
                    for unit in &units {
                        d.slots.iter_mut().step_by(2).for_each(|slot| *slot = None);
                        if d.push(unit, &mut sink).is_err() {
                            return d.stats();
                        }
                    }
                    let _ = d.finish(&mut sink);
                    d.stats()
                };
                decode_threaded(Threads::new(threads), Limits::default(), body).unwrap()
            };
            let one = run(1);
            missing += one.missing_references;
            for threads in [2, 5] {
                assert_eq!(run(threads), one, "{name}, {threads} threads, {fail_at}");
            }
        }
    }
    assert!(missing > 50, "{missing}");
}

#[test]
fn a_frame_waits_for_the_segments_it_takes_from_another() {
    // Of the frames each could start from, one that is read but for its segments and motion.
    let unread = |of: &Stored, setup: &crate::decoder::setup::Setup| {
        let picture = crate::finished::Finished::new(of.picture.shape);
        let stored = Stored::new(&setup.ctx_unread(), picture);
        stored.set_cdfs(setup.start_cdfs());
        std::sync::Arc::new(stored)
    };
    let mut waited = [0; 2];
    let crafted = (0..40).map(|seed| {
        let config = Config {
            inter: true,
            segments: true,
            ..Config::random(seed, [64, 64])
        };
        craft(&config).units
    });
    for units in crafted {
        let mut d = Decoder::new(&Limits::default());
        for unit in &units {
            for frame in &d.read_unit(unit).unwrap() {
                let Some(decode) = &frame.decode else {
                    continue;
                };
                let mut setup = d.setup(frame, decode).unwrap();
                let mut source = crate::decoder::FromUnit(unit);
                let decoded = d.decode(&setup, &mut source).unwrap();
                d.keep(decode.slot, decoded);
                assert!(setup.ready());
                let Some(primary) = setup.primary.clone() else {
                    continue;
                };
                let primary = unread(&primary, &setup);
                setup.primary = Some(primary.clone());
                let takes = setup.header.segmentation.segmentation_enabled;
                assert_eq!(setup.ready(), !takes);
                waited[usize::from(takes)] += 1;
                primary.set_read(Read::default());
                assert!(setup.ready());
            }
        }
    }
    assert!(waited.iter().all(|&n| n > 5), "{waited:?}");
}

#[test]
fn frames_still_decoding_as_the_workers_stop_are_not_handed_on() {
    let streams = committed();
    let mut late = 0;
    // Whether a frame is still decoding then is up to the machine: a busy one may have finished
    // them all, so go round until one was. Every round checks every frame.
    for _ in 0..50 {
        for (name, units) in &streams {
            let (want, ..) = decode(units, 1, |_, _| {});
            for threads in [2, 3, 5, 8] {
                let mut kept = Decoder::new(&Limits::default());
                let frames = std::cell::RefCell::new(Vec::new());
                let mut sink = |f: &Frame<'_>| {
                    frames.borrow_mut().push((f.size, f.data.to_vec()));
                    Ok(())
                };
                decode_threaded(Threads::new(threads), Limits::default(), |d| {
                    for unit in units {
                        d.push(unit, &mut sink).unwrap();
                    }
                    std::mem::swap(d, &mut kept);
                })
                .unwrap();
                let before = frames.borrow().len();
                let ended = kept.finish(&mut sink);
                let got = frames.borrow();
                late += got.len() - before;
                assert!(got[..] == want[..got.len()], "{name}, {threads} threads");
                let thread = Err(DecodeError::Stream(Error::Thread));
                assert!(ended == thread || got.len() == want.len(), "{name}");
            }
        }
        if late > 0 {
            break;
        }
    }
    assert!(late > 0);
}
