//! Each kernel beside its twin, on whichever instructions the processor has.

use super::*;
use crate::synth::Rng;

/// How often each kernel is tried.
const TRIES: usize = if cfg!(miri) { 25 } else { 4000 };

/// The width and the lines of the planes the kernels work on.
const WIDE: usize = 48;
const LINES: usize = 24;

/// Samples of every sort: any, near each other, and at the ends of their range.
fn samples(rng: &mut Rng) -> Vec<u8> {
    let kind = rng.below(4);
    let base = rng.below(256) as i32;
    let near = |rng: &mut Rng, by: u32| base + rng.below(2 * by + 1) as i32 - by as i32;
    (0..WIDE * LINES)
        .map(|_| match kind {
            0 => rng.below(256) as u8,
            1 => near(rng, 4).clamp(0, 255) as u8,
            2 => near(rng, 20).clamp(0, 255) as u8,
            _ => (rng.below(2) * 255) as u8,
        })
        .collect()
}

/// A block of 16 or 8 samples by up to 16, moved by any part of a sample but none.
fn part(rng: &mut Rng) -> Part {
    let moved = 1 + rng.below(15) as usize;
    Part {
        fx: moved & 3,
        fy: moved >> 2,
        size: (
            if rng.below(2) == 0 { 8 } else { 16 },
            [4, 8, 16][rng.below(3) as usize],
        ),
        rnd: rng.below(2) as i16,
    }
}

/// The place of a block's source, with room for the samples around it.
fn source<'a>(rng: &mut Rng, data: &'a [u8]) -> Source<'a> {
    Source {
        data,
        at: (1 + rng.below(3) as usize) * WIDE + 1 + rng.below(20) as usize,
        stride: WIDE,
    }
}

/// Runs `kernel` and `twin` on the block at line 2 of a copy each of `plane`, and compares all of
/// it: nothing beside the block may change.
fn compare(plane: &[u8], what: &str, kernel: impl Fn(Place<'_>), twin: impl Fn(Place<'_>)) {
    let (mut vector, mut plain) = (plane.to_vec(), plane.to_vec());
    let place = |data| Place {
        data,
        at: 2 * WIDE + 5,
        pitch: WIDE,
    };
    kernel(place(&mut vector));
    twin(place(&mut plain));
    assert_eq!(vector, plain, "{what}");
}

#[test]
fn bicubic_prediction_is_the_twin_s() {
    let mut rng = Rng::new(1);
    for _ in 0..TRIES {
        let (from, to) = (samples(&mut rng), samples(&mut rng));
        let (src, part) = (source(&mut rng, &from), part(&mut rng));
        let twin = |out: Place<'_>| mc::bicubic_twin(src, part, out);
        let kernel = |out: Place<'_>| bicubic(src, part, out);
        compare(&to, &format!("{part:?}"), kernel, twin);
    }
}

#[test]
fn bilinear_prediction_is_the_twin_s() {
    let mut rng = Rng::new(2);
    for _ in 0..TRIES {
        let (from, to) = (samples(&mut rng), samples(&mut rng));
        let (src, part) = (source(&mut rng, &from), part(&mut rng));
        let twin = |out: Place<'_>| mc::bilinear_twin(src, part, out);
        let kernel = |out: Place<'_>| bilinear(src, part, out);
        compare(&to, &format!("{part:?}"), kernel, twin);
    }
}

#[test]
fn two_blocks_at_once_are_the_twin_s() {
    let mut rng = Rng::new(3);
    for _ in 0..TRIES {
        let planes = [samples(&mut rng), samples(&mut rng)];
        let mut part = part(&mut rng);
        part.size.0 = if rng.below(2) == 0 { 4 } else { 8 };
        let first = source(&mut rng, &planes[0]);
        let second = Source {
            data: &planes[1],
            ..first
        };
        let mut vector = [samples(&mut rng), samples(&mut rng)];
        let mut plain = vector.clone();
        let places = |planes: &mut [Vec<u8>; 2], run: &mut dyn FnMut([Place<'_>; 2])| {
            let [a, b] = planes;
            run([a, b].map(|data| Place {
                data,
                at: 2 * WIDE + 5,
                pitch: WIDE,
            }));
        };
        places(&mut vector, &mut |outs| {
            bilinear_pair([first, second], part, outs);
        });
        places(&mut plain, &mut |[a, b]| {
            mc::bilinear_twin(first, part, a);
            mc::bilinear_twin(second, part, b);
        });
        assert_eq!(vector, plain, "{part:?}");
    }
}

#[test]
fn averages_and_copies_are_the_twin_s() {
    let mut rng = Rng::new(4);
    for _ in 0..TRIES {
        let (from, to) = (samples(&mut rng), samples(&mut rng));
        let (src, size) = (source(&mut rng, &from), part(&mut rng).size);
        let what = format!("{size:?}");
        let twin = |out: Place<'_>| mc::average_twin(out, src, size);
        compare(&to, &what, |out: Place<'_>| average(out, src, size), twin);
        // A copy is what a prediction of no part of a sample gives.
        let still = Part {
            fx: 0,
            fy: 0,
            size,
            rnd: 0,
        };
        let kernel = |out: Place<'_>| match size.0 {
            16 => copy::<16>(src, size.1, out),
            _ => copy::<8>(src, size.1, out),
        };
        compare(&to, &what, kernel, |out: Place<'_>| {
            mc::bilinear_twin(src, still, out)
        });
    }
}

/// Coefficients or a residual of every sort: few or many, small or as large as 16 bits hold.
fn block(rng: &mut Rng) -> Block {
    let mut block = [0i16; 64];
    let most = [1, 4, 20, 64][rng.below(4) as usize];
    let within = [1, 4, 8][rng.below(3) as usize];
    let size = [8, 300, 2048, 32767][rng.below(4) as usize];
    for _ in 0..most {
        let at = (rng.below(within) * 8 + rng.below(within)) as usize;
        block[at] = (rng.below(2 * size + 2) as i32 - size as i32 - 1) as i16;
    }
    block
}

#[test]
fn inverse_transforms_are_the_twin_s() {
    let mut rng = Rng::new(5);
    for i in 0..TRIES {
        let (width, height) = [(8, 8), (8, 4), (4, 8), (4, 4)][i % 4];
        let x = if width == 4 {
            rng.below(2) as usize * 4
        } else {
            0
        };
        let y = if height == 4 {
            rng.below(2) as usize * 4
        } else {
            0
        };
        let coefficients = block(&mut rng);
        let (mut vector, mut twin) = (coefficients, coefficients);
        inverse(&mut vector, x, y, width, height);
        transform::inverse(&mut twin, x, y, width, height);
        assert_eq!(
            vector, twin,
            "{width} x {height} at {x}, {y}: {coefficients:?}"
        );
    }
}

#[test]
fn residue_is_put_and_added_as_by_the_twin() {
    let mut rng = Rng::new(6);
    for _ in 0..TRIES {
        let (to, block) = (samples(&mut rng), block(&mut rng));
        let bias = if rng.below(2) == 0 { 0 } else { 128 };
        compare(
            &to,
            "put",
            |out| put(out.data, out.at, out.pitch, &block, bias),
            |out| frame::put_block(out.data, out.at, out.pitch, &block, bias),
        );
        compare(
            &to,
            "added",
            |out| add(out.data, out.at, out.pitch, &block),
            |out| frame::add_block(out.data, out.at, out.pitch, &block),
        );
    }
}

/// Masks for `count` edges, some of them of none of their segments.
fn masks(rng: &mut Rng, count: usize) -> Vec<u8> {
    (0..count).map(|_| rng.below(4) as u8).collect()
}

/// A plane with steps a loop filter takes for a block's edges: every four samples each way.
fn stepped(rng: &mut Rng) -> Vec<u8> {
    let mut plane = samples(rng);
    let step = rng.below(24) as u8;
    for (i, v) in plane.iter_mut().enumerate() {
        if (i % WIDE / 4 + i / WIDE / 4) % 2 == 1 {
            *v = v.saturating_add(step);
        }
    }
    plane
}

#[test]
fn level_edges_are_filtered_as_by_the_twin() {
    let mut rng = Rng::new(7);
    for _ in 0..TRIES {
        let plane = stepped(&mut rng);
        let pq = 1 + rng.below(31) as i16;
        let masks = masks(&mut rng, 5);
        let pitch = if rng.below(2) == 0 { WIDE } else { 2 * WIDE };
        let at = 8 * WIDE + 4 * rng.below(3) as usize;
        let (mut vector, mut twin) = (plane.clone(), plane);
        level(&mut vector, at, pitch, pq, &masks);
        level_twin(&mut twin, at, pitch, pq, &masks);
        assert_eq!(vector, twin, "{pq} {masks:?} {at} {pitch}");
    }
}

#[test]
fn upright_edges_are_filtered_as_by_the_twin() {
    let mut rng = Rng::new(8);
    for _ in 0..TRIES {
        let plane = stepped(&mut rng);
        let pq = 1 + rng.below(31) as i16;
        let step = if rng.below(2) == 0 { 4 } else { 8 };
        // Along whole lines: at a plane's sides there is no edge.
        let mut masks = masks(&mut rng, WIDE / step);
        let (first, last) = if step == 8 {
            (0, None)
        } else {
            (4, Some(WIDE / 4 - 1))
        };
        match last {
            Some(last) => masks[last] = 0,
            None => masks[0] = 0,
        }
        let at = rng.below(3) as usize * 8 * WIDE + first;
        let fields = rng.below(2) == 1;
        let (mut vector, mut twin) = (plane.clone(), plane);
        uprights(&mut vector, at, (step, WIDE), fields, pq, &masks);
        uprights_twin(&mut twin, at, (step, WIDE), fields, pq, &masks);
        assert_eq!(vector, twin, "{pq} {masks:?} {at} {step} {fields}");
    }
}
