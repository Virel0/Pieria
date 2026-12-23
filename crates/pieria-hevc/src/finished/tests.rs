use pieria_headers::hevc::{parse_picture, parse_sequence};

use super::*;
use crate::craft::{Config, parameter_sets};
use crate::picture::Current;

/// The layout of a picture of 64x64 samples in 16x16 coding tree blocks.
fn layout() -> Layout {
    let limits = Limits::default();
    let sets = parameter_sets(&Config {
        size: [64, 64],
        ..Config::default()
    });
    let sps = parse_sequence(&sets[1], &limits).unwrap();
    let pps = parse_picture(&sets[2], &sps).unwrap();
    Layout::new(&sps, &pps, &limits).unwrap()
}

#[test]
fn a_picture_starts_with_no_motion_from_the_one_before() {
    let (limits, pool, layout) = (Limits::default(), Pool::default(), layout());
    let mut pic = Current::default();
    let begin = |pic: &mut Current| {
        let out = Arc::new(Picture::new(&layout, 8, 0, &limits, &pool).unwrap());
        out.slices.set(vec![SliceInfo::default()]).unwrap();
        pic.begin(&layout, Arc::clone(&out), &limits, false)
            .unwrap();
        pic.cover(layout.height);
        pic.ctb_slice.fill(0);
        out
    };
    let finish = |pic: &mut Current| {
        pic.hand_on_motion(layout.height, layout.ctbs_high, &layout);
        pic.out.take().unwrap().publish(layout.height);
    };
    let before = begin(&mut pic);
    let moved = Motion {
        mv: [[5, -7]; 2],
        ref_idx: [0, 1],
    };
    pic.motion.each(0, 0, 16, 16, |m| *m = moved);
    finish(&mut pic);
    assert_eq!(before.collocated(20, 40).unwrap().0, moved);
    // Its buffers go back to the pool, and the next picture takes them.
    drop(before);
    let after = begin(&mut pic);
    assert!(pool.lock().unwrap().is_empty());
    assert_eq!(pic.motion_at(20, 40), Motion::default());
    finish(&mut pic);
    assert!(after.collocated(20, 40).is_none());
}

#[test]
fn a_reader_waits_for_its_lines_alone() {
    let layout = layout();
    let pic = Picture::new(&layout, 8, 0, &Limits::default(), &Pool::default()).unwrap();
    let Planes::Bytes([luma, ..]) = &pic.planes else {
        panic!("8 bits are bytes");
    };
    std::thread::scope(|scope| {
        let reader = scope.spawn(|| {
            pic.wait(20);
            let Part::Bytes(seen) = pic.view(0).samples else {
                panic!("8 bits are bytes");
            };
            assert!(seen.len() >= 20 * 64 && seen[..20 * 64].iter().all(|&s| s == 3));
        });
        for end in [12, 28] {
            luma.fill(end * 64, |_, room| room.fill(3));
            pic.publish(end);
        }
        reader.join().unwrap();
    });
    assert!(!pic.finished());
    // A picture given up is finished, with no more lines than were written.
    pic.give_up();
    pic.wait_all();
    assert_eq!(pic.view(0).at(0, 28), 28 * 64);
    let Part::Bytes(seen) = pic.view(0).samples else {
        panic!("8 bits are bytes");
    };
    assert_eq!(seen.len(), 28 * 64);
}
