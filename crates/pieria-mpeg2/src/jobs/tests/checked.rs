//! Jobs from a reader made with [`Stream::checked`]: the decoder's frames where the stream is whole,
//! and where it's damaged pictures that hold each macroblock once and none that can't be read, which
//! the stand-in for a GPU asserts as it decodes them.

use super::*;
use crate::bits::Bits;
use crate::jobs::check::whole;
use crate::synth::Rng;
use crate::{filler, slice};

/// The steps a checked reader comes to for `data`.
fn checked(data: &[u8]) -> (Vec<Step>, Stats) {
    let mut s = Stream::checked(&Limits::default());
    let mut steps = Vec::new();
    for (n, piece) in (0..).zip(pieces(data)) {
        s.set_tag(Some(n));
        s.push(piece, &mut steps).unwrap();
    }
    s.finish(&mut steps).unwrap();
    (steps, s.stats())
}

/// What the stand-in makes of a checked reader's steps for `data`, and what the stream held.
fn through_the_gpu(data: &[u8]) -> (Vec<Shown>, Stats) {
    let (steps, stats) = checked(data);
    for job in jobs(&steps) {
        assert!(whole(job), "a picture in part, or damaged");
    }
    (carried_out(&steps), stats)
}

/// Where each slice of `data` is: from its start code to the next start code.
fn slices(data: &[u8]) -> Vec<(usize, usize)> {
    let at = |from| crate::decoder::find_start(data, from);
    let mut found = Vec::new();
    let mut next = at(0);
    while let Some(start) = next {
        next = at(start + 1);
        if matches!(data.get(start + 3), Some(1..=0xAF)) {
            found.push((start, next.unwrap_or(data.len())));
        }
    }
    found
}

#[test]
fn whole_streams_come_to_the_decoders_frames() {
    for name in [
        "progressive",
        "interlaced",
        "alternate",
        "odd",
        "odd-49x37",
        "fields",
    ] {
        let data = file(&format!("{name}.m2v"));
        let (got, stats) = through_the_gpu(&data);
        assert!(got == decoded(&data), "{name}");
        assert_eq!((stats.damaged_slices, stats.concealed), (0, 0), "{name}");
    }
    for seed in 0..40 {
        let data = synthetic(seed, false);
        let (got, stats) = through_the_gpu(&data);
        assert!(got == decoded(&data), "seed {seed}");
        assert_eq!((stats.damaged_slices, stats.concealed), (0, 0));
    }
}

/// A slice cut short in a predicted picture is kept up to its last whole macroblock, and the rest of
/// its row shows the frame before, as the decoder shows it.
#[test]
fn a_slice_cut_short_shows_what_the_decoder_shows() {
    let (mut partly, mut seen) = (0, 0);
    for data in [file("progressive.m2v"), synthetic(7, false)] {
        let (steps, stats) = checked(&data);
        let kinds: Vec<_> = jobs(&steps)
            .iter()
            .flat_map(|j| j.slices.iter().map(|_| (j.kind, j.forward == Some(j.slot))))
            .collect();
        let places = slices(&data);
        // One slice a row in both streams, and nothing made up.
        assert_eq!((kinds.len(), stats.concealed), (places.len(), 0));
        for (&(start, end), &(kind, alone)) in places.iter().zip(&kinds) {
            // What an I-picture or a field alone lacks can only be grey here.
            if kind == PictureType::I || alone {
                continue;
            }
            let cut = [&data[..start + 4 + (end - start - 4) / 2], &data[end..]].concat();
            let (got, stats) = through_the_gpu(&cut);
            let want = decoded(&cut);
            assert_eq!(got.len(), want.len());
            let other: Vec<_> = (0..got.len()).filter(|&n| got[n] != want[n]).collect();
            // The decoder goes on with a B-picture's vectors over macroblocks skipped before a damaged
            // one. No other picture is predicted from it.
            let most = usize::from(kind == PictureType::B);
            assert!(
                other.len() <= most,
                "frames {other:?}, the slice at {start} cut"
            );
            seen += 1;
            partly += u64::from(stats.damaged_slices == 1 && stats.concealed > 0);
        }
    }
    assert!(seen > 20 && partly > seen / 2, "{partly} of {seen}");
}

/// Bytes changed at random after the headers: the stand-in is given nothing it can't decode, and as many
/// frames come out as from the decoder.
#[test]
fn damage_never_reaches_the_gpu() {
    let mut damaged = 0;
    for (name, data) in [
        ("progressive", file("progressive.m2v")),
        ("interlaced", file("interlaced.m2v")),
        ("alternate", file("alternate.m2v")),
        ("fields", synthetic(11, false)),
    ] {
        let places = slices(&data);
        for seed in 0..60 {
            let mut rng = Rng(seed);
            let mut bad = data.clone();
            for _ in 0..=rng.below(6) {
                let (start, end) = places[rng.below(places.len() as u32) as usize];
                let at = start + 4 + rng.below((end - start - 4) as u32) as usize;
                // Never a new start code: each is a picture's or a sequence's to make.
                bad[at] = (bad[at] ^ 1 << rng.below(8)).max(2);
            }
            let (got, stats) = through_the_gpu(&bad);
            assert_eq!(got.len(), decoded(&bad).len(), "{name}, seed {seed}");
            damaged += stats.damaged_slices;
        }
    }
    assert!(damaged > 100, "{damaged}");
}

/// `progressive.m2v` with its first picture's second row, of four macroblocks, in slices of its own
/// made of `bytes`.
fn second_row(rows: &[&[u8]]) -> (Vec<(u32, u32)>, Stats) {
    let data = file("progressive.m2v");
    let (start, end) = slices(&data)[1];
    let mut row = Vec::new();
    for bytes in rows {
        row.extend_from_slice(&[0, 0, 1, 2]);
        row.extend_from_slice(bytes);
    }
    let (steps, stats) = checked(&[&data[..start], &row, &data[end..]].concat());
    let job = jobs(&steps)[0];
    assert!(whole(job));
    carried_out(&steps);
    let second = job.slices.iter().filter(|s| s.row == 1);
    (second.map(|s| (s.row, s.column)).collect(), stats)
}

#[test]
fn gaps_between_slices_are_made_up_and_overlaps_left_out() {
    // A grey macroblock of an I-picture at each column (`increment`), as a slice.
    let grey = |increment: &str| {
        let mut w = crate::synth::Writer::default();
        w.code("00001 0");
        w.code(increment);
        w.code("1 10010 10010 10010 10010 0010 0010");
        w.data
    };
    let [first, second, third, fourth] = ["1", "011", "010", "0011"].map(grey);
    let (columns, stats) = second_row(&[&first, &second, &third, &fourth]);
    assert_eq!(columns, [(1, 0), (1, 1), (1, 2), (1, 3)]);
    assert_eq!((stats.damaged_slices, stats.concealed), (0, 0));
    // One lost in the middle, and those at both ends.
    let (columns, stats) = second_row(&[&first, &third, &fourth]);
    assert_eq!(columns, [(1, 0), (1, 1), (1, 2), (1, 3)]);
    assert_eq!((stats.damaged_slices, stats.concealed), (0, 1));
    let (columns, stats) = second_row(&[&third]);
    assert_eq!(columns, [(1, 0), (1, 2), (1, 3)]);
    assert_eq!((stats.damaged_slices, stats.concealed), (0, 3));
    // One that starts where the slice before it already was.
    let mut both = crate::synth::Writer::default();
    both.code("00001 0");
    for _ in 0..2 {
        both.code("1 1 10010 10010 10010 10010 0010 0010");
    }
    let (columns, stats) = second_row(&[&both.data, &second, &third]);
    assert_eq!(columns, [(1, 0), (1, 2), (1, 3)]);
    assert_eq!((stats.damaged_slices, stats.concealed), (1, 1));
}

#[test]
fn a_gap_past_the_33rd_column_is_made_up_from_there() {
    // Table B.1's largest increment is 33, and 40 is an escape and 7.
    let coding = made_up(PictureType::P, Structure::Frame);
    let picture = (PictureType::P, &coding);
    for start in [1, 32, 33, 34, 66, 67, 119] {
        let (bytes, header) = filler::slice_of(picture, (0, start..120), Shows::Forward, false);
        let mut bits = Bits::new(&bytes);
        bits.skip(header);
        assert_eq!(slice::address_increment(&mut bits, 120), Ok(start + 1));
    }
}

#[test]
fn weights_of_zero_become_one() {
    let mut data = file("alternate.m2v");
    // The sequence header's intra matrix starts after 62 bits and its flag, a byte's last bit but one.
    let at = 4 + 8;
    assert_eq!((data[at - 1] & 1, data[at] >> 1), (0, 8 & 0x7F));
    data[at] &= 1;
    let of = |steps: &[Step]| jobs(steps)[0].matrices[0][0];
    assert_eq!((of(&steps(&data).0), of(&checked(&data).0)), (0, 1));
}
