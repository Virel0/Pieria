use super::*;

/// Sends blocks of `lens` samples through a sink with `trim`, cutting the block at `cut` (its
/// index, samples dropped from its end, most kept) as a container would, and gives each block
/// handed out as its two channels' samples.
fn run(trim: Trim, lens: &[usize], cut: Option<(usize, u64, Option<u64>)>) -> Vec<Vec<i32>> {
    let mut out = Vec::new();
    let mut each = |audio: &Audio<'_>, _: &[u32]| {
        let Audio::Int(block) = audio else {
            return Ok(ControlFlow::Continue(()));
        };
        out.push(block.samples.to_vec());
        Ok(ControlFlow::Continue(()))
    };
    let mut sink = Sink::new(&mut each, trim);
    let mut next = 0;
    for (i, &len) in lens.iter().enumerate() {
        // Channel 0 counts up from where the block starts; channel 1 is its negative.
        let first: Vec<i32> = (next..next + len as i32).collect();
        let second: Vec<i32> = first.iter().map(|s| -s).collect();
        next += len as i32;
        let samples = [first, second].concat();
        let block = Block {
            sample_rate: 8000,
            bits_per_sample: 16,
            channels: 2,
            len,
            samples: &samples,
        };
        if let Some((_, tail, most)) = cut.filter(|c| c.0 == i) {
            sink.cut_next(tail, most);
        }
        if sink.send(&Audio::Int(block), &[0, 0]).unwrap().is_break() {
            break;
        }
    }
    out
}

#[test]
fn hands_blocks_on_whole_without_a_trim() {
    let out = run(Trim::default(), &[3, 2], None);
    assert_eq!(out, [vec![0, 1, 2, 0, -1, -2], vec![3, 4, -3, -4]]);
}

#[test]
fn drops_the_start_across_blocks_and_stops_after_what_it_keeps() {
    let trim = Trim {
        skip: 4,
        keep: Some(3),
    };
    let out = run(trim, &[3, 3, 3, 3], None);
    assert_eq!(out, [vec![4, 5, -4, -5], vec![6, -6]]);
}

#[test]
fn cuts_one_blocks_end_or_length() {
    let out = run(Trim::default(), &[4, 4, 4], Some((1, 3, None)));
    assert_eq!(out[1], [4, -4]);
    let out = run(Trim::default(), &[4, 4, 4], Some((1, 0, Some(2))));
    assert_eq!(out[1], [4, 5, -4, -5]);
    // Only the block it was set for.
    assert_eq!(out[2].len(), 8);
    // A cut longer than the block leaves nothing of it.
    let out = run(Trim::default(), &[4, 4], Some((0, 9, None)));
    assert_eq!(out, [vec![4, 5, 6, 7, -4, -5, -6, -7]]);
}
