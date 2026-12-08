use pieria_core::audio::FloatBlock;

use super::*;
use crate::testing::Writer;

/// A long-window channel whose only line, 1, is the first of band `band` (4 lines wide at
/// 48000 Hz below band 10), at scale factor 200, so it decodes to exactly 1.
fn channel(w: &mut Writer, band: u32) {
    w.long(200, band + 1, 0, 0);
    if band > 0 {
        w.section(0, band, false);
    }
    w.section(1, 1, false).sf(0).put(0, 3).book1([1, 0, 0, 0]);
}

/// A program configuration with pairs `front` and coupling channels with tags `coupling`.
fn program(w: &mut Writer, front: &[u32], coupling: &[u32]) {
    w.put(5, 3).put(0, 4).put(1, 2).put(3, 4);
    w.put(front.len() as u32, 4).put(0, 8).put(0, 2 + 3);
    w.put(coupling.len() as u32, 4).put(0, 3);
    for &tag in front {
        w.put(1, 1).put(tag, 4);
    }
    for &tag in coupling {
        w.put(0, 1).put(tag, 4);
    }
    w.put(0, ((8 - w.len() % 8) % 8) as u32).put(0, 8);
}

/// Pair `tag`: a line in band 1 on the left, band 9 on the right.
fn pair(w: &mut Writer, tag: u32) {
    w.put(1, 3).put(tag, 4).put(0, 1);
    channel(w, 1);
    channel(w, 9);
}

/// A gain list after the first.
enum List {
    Common(i8),
    Bands(i8),
}

/// A dependent coupling channel element with tag `tag` on pairs `targets` (tag, left, right),
/// added before TNS, its line in band 6, then `lists` (one codeword: its one coded band).
fn coupling(w: &mut Writer, tag: u32, targets: &[(u32, u32, u32)], sign: u32, lists: &[List]) {
    w.put(2, 3)
        .put(tag, 4)
        .put(0, 1)
        .put(targets.len() as u32 - 1, 3);
    for &(t, left, right) in targets {
        w.put(1, 1).put(t, 4).put(left, 1).put(right, 1);
    }
    w.put(0, 1).put(sign, 1).put(1, 2);
    channel(w, 6);
    for list in lists {
        let (common, d) = match *list {
            List::Common(d) => (1, d),
            List::Bands(d) => (0, d),
        };
        w.put(common, 1).sf(d);
    }
}

/// Line 24 (band 6's first) of each channel after decoding `frame`.
fn line_24(d: &mut Decoder, frame: &Writer) -> Result<Vec<f32>, Error> {
    d.decode(&frame.bytes())?;
    Ok(d.channels.iter().map(|c| c.spectrum[24]).collect())
}

#[test]
fn gains_follow_the_measured_law() {
    let bits = Bits::new(&[]);
    let close = |v: i32, scale: u32, sign: bool, want: f64| {
        let g = gain(v, scale, sign, &bits).unwrap();
        assert!(
            (f64::from(g) - want).abs() < 1e-6,
            "{v} {scale} {sign}: {g}"
        );
    };
    close(0, 0, false, 1.0);
    close(2, 1, false, 0.5f64.sqrt());
    close(-1, 3, false, 2.0);
    // With the sign flag, the lowest bit is the sign, the rest shifted down the value.
    close(3, 2, true, -0.5f64.sqrt());
    close(-3, 0, true, -2f64.powf(0.25));
    close(4, 3, true, 0.25);
    // 2^1200 is no f32.
    assert!(matches!(
        gain(-1200, 3, false, &bits),
        Err(Error::Invalid { .. })
    ));
}

#[test]
fn adds_its_spectrum_at_each_lists_gain() {
    let mut d = Decoder::new(48000, 0).unwrap();
    let mut w = Writer::default();
    program(&mut w, &[0], &[0]);
    pair(&mut w, 0);
    // Both channels, each its own list: the first 1, the second 2^(-8 x 2 / 8).
    coupling(&mut w, 0, &[(0, 1, 1)], 0, &[List::Common(8)]);
    w.put(7, 3);
    assert_eq!(line_24(&mut d, &w).unwrap(), [1.0, 0.25]);
    // Neither flag: both channels on one list. Before its target in the frame.
    let mut w = Writer::default();
    coupling(&mut w, 0, &[(0, 0, 0)], 0, &[]);
    pair(&mut w, 0);
    w.put(7, 3);
    assert_eq!(line_24(&mut d, &w).unwrap(), [1.0, 1.0]);
    // A per-band list with the sign flag: value 3 is -2^(-1 x 2 / 8).
    let mut w = Writer::default();
    pair(&mut w, 0);
    coupling(&mut w, 0, &[(0, 0, 1), (0, 1, 0)], 1, &[List::Bands(3)]);
    w.put(7, 3);
    let got = line_24(&mut d, &w).unwrap();
    assert!((got[0] + 2f32.powf(-0.25)).abs() < 1e-6, "{got:?}");
    assert_eq!(got[1], 1.0);
}

#[test]
fn a_target_the_program_lacks_is_stepped_over_with_its_lists() {
    let mut d = Decoder::new(48000, 0).unwrap();
    let mut w = Writer::default();
    program(&mut w, &[0], &[0]);
    pair(&mut w, 0);
    let lists = [List::Common(0), List::Common(8), List::Common(16)];
    coupling(&mut w, 0, &[(1, 1, 1), (0, 1, 1)], 0, &lists);
    w.put(7, 3);
    assert_eq!(line_24(&mut d, &w).unwrap(), [0.25, 2f32.powf(-4.0)]);
}

#[test]
fn every_listed_coupling_channel_comes_once_a_frame() {
    let mut d = Decoder::new(48000, 0).unwrap();
    let frame = |program_too: bool, tags: &[u32]| {
        let mut w = Writer::default();
        if program_too {
            program(&mut w, &[0], &[0]);
        }
        pair(&mut w, 0);
        for &tag in tags {
            coupling(&mut w, tag, &[(0, 0, 0)], 0, &[]);
        }
        w.put(7, 3);
        w.bytes()
    };
    let invalid = |r: Result<FloatBlock<'_>, Error>| matches!(r, Err(Error::Invalid { .. }));
    // ffmpeg makes a tag the program doesn't list an error, and a missing one it adds as the
    // last frame had it.
    assert!(invalid(d.decode(&frame(true, &[1]))));
    assert!(invalid(d.decode(&frame(true, &[]))));
    assert!(invalid(d.decode(&frame(true, &[0, 0]))));
    assert!(d.decode(&frame(true, &[0])).is_ok());
    assert!(invalid(d.decode(&frame(false, &[]))));
    assert!(d.decode(&frame(false, &[0])).is_ok());
    assert_eq!(d.refusal(), None);
}

#[test]
fn a_change_of_program_with_coupling_channels_refuses_the_stream() {
    let mut d = Decoder::new(48000, 0).unwrap();
    let frame = |front: u32, coupling_tags: &[u32]| {
        let mut w = Writer::default();
        program(&mut w, &[front], coupling_tags);
        pair(&mut w, front);
        for &tag in coupling_tags {
            coupling(&mut w, tag, &[(front, 0, 0)], 0, &[]);
        }
        w.put(7, 3);
        w.bytes()
    };
    assert!(d.decode(&frame(0, &[0])).is_ok());
    assert!(d.decode(&frame(0, &[0])).is_ok());
    // A frame that doesn't decode is damage: the layout stays.
    let mut damaged = frame(1, &[0]);
    damaged.truncate(damaged.len() - 8);
    assert!(matches!(d.decode(&damaged), Err(Error::Truncated { .. })));
    assert!(d.decode(&frame(0, &[0])).is_ok());
    assert!(matches!(
        d.decode(&frame(1, &[0])),
        Err(Error::Unsupported { .. })
    ));
    assert!(d.refusal().is_some());
    assert_eq!(d.output_rate(), Some(48000));
    assert!(d.decode(&frame(0, &[0])).is_err());
    // From a program without coupling channels to one with them, too.
    let mut d = Decoder::new(48000, 0).unwrap();
    assert!(d.decode(&frame(0, &[])).is_ok());
    assert!(d.decode(&frame(1, &[0])).is_err());
    assert!(d.refusal().is_some());
}
