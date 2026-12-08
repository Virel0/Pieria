use super::*;
use crate::testing::{Writer, line_frame, silent_frame};

/// The spectrum of channel `c` after the frame `data`, read back through the decoder's channels.
fn spectrum(decoder: &Decoder, c: usize) -> &[f32] {
    &decoder.channels[c].spectrum
}

#[test]
fn a_line_at_scale_factor_200_is_one() {
    let mut d = Decoder::new(48000, 1).unwrap();
    d.decode(&line_frame(200, [1, 0, 0, -1], 0)).unwrap();
    assert_eq!(&spectrum(&d, 0)[..4], &[1.0, 0.0, 0.0, -1.0]);
    d.decode(&line_frame(204, [1, 0, 0, 0], 0)).unwrap();
    assert!((spectrum(&d, 0)[0] - 2.0).abs() < 1e-6);
}

#[test]
fn refusals() {
    let unsupported = |r: Result<Decoder, Error>| matches!(r, Err(Error::Unsupported { .. }));
    // 7350 Hz is decoded, with 8000 Hz's bands, as ffmpeg decodes it.
    assert!(Decoder::new(7350, 1).is_ok());
    assert!(unsupported(Decoder::new(44100, 0)));
    assert!(unsupported(Decoder::new(44100, 8)));
    assert!(unsupported(Decoder::new(44101, 2)));
    let mut d = Decoder::new(48000, 1).unwrap();
    // A coupling channel, a program configuration, and a fill element carrying SBR.
    for (id, fill) in [(2, None), (5, None), (6, Some(0xD0u32))] {
        let mut w = Writer::default();
        w.put(id, 3).put(1, 4);
        if let Some(byte) = fill {
            w.put(byte, 8);
        }
        assert!(
            matches!(d.decode(&w.bytes()), Err(Error::Unsupported { .. })),
            "{id}"
        );
    }
    // A pair where the configuration has a single channel, and a frame with no channel.
    let mut w = Writer::default();
    w.put(1, 3).put(0, 4).put(0, 1);
    assert!(matches!(d.decode(&w.bytes()), Err(Error::Invalid { .. })));
    let mut w = Writer::default();
    w.put(7, 3);
    assert!(matches!(d.decode(&w.bytes()), Err(Error::Invalid { .. })));
}

#[test]
fn data_and_fill_are_stepped_over() {
    let mut d = Decoder::new(48000, 1).unwrap();
    let mut w = Writer::default();
    // A data stream element of 300 bytes, aligned; a fill element of 20.
    w.put(4, 3).put(0, 4).put(1, 1).put(255, 8).put(45, 8);
    while w.len() % 8 != 0 {
        w.put(0, 1);
    }
    for _ in 0..300 {
        w.put(0xA5, 8);
    }
    w.put(6, 3).put(15, 4).put(6, 8);
    for _ in 0..20 {
        w.put(0, 8);
    }
    w.put(0, 3)
        .put(0, 4)
        .long(200, 1, 0, 0)
        .section(1, 1, false);
    w.sf(0).put(0, 3).book1([1, 0, 0, 0]).put(7, 3);
    d.decode(&w.bytes()).unwrap();
    assert_eq!(spectrum(&d, 0)[0], 1.0);
}

#[test]
fn a_frame_that_fails_changes_nothing() {
    let mut d = Decoder::new(48000, 1).unwrap();
    d.decode(&line_frame(200, [1, 0, 0, 0], 0)).unwrap();
    let before = d.synth[0].clone();
    assert!(d.decode(&[0x20, 0x00]).is_err());
    let mut a = d.decode(&silent_frame()).unwrap().samples.to_vec();
    let mut fresh = Decoder::new(48000, 1).unwrap();
    fresh.synth[0] = before;
    let b = fresh.decode(&silent_frame()).unwrap().samples.to_vec();
    a.retain(|s| s.is_finite());
    assert_eq!(a, b);
}

/// A channel pair over two bands, common window: mask and flags, then each channel's books, its
/// band values (a scale factor difference, an intensity position or a 9-bit noise start) and
/// the book 1 values of its normal bands.
/// One channel of [`pair`]: books, band values, book 1 lines.
type Side<'a> = (&'a [u32], &'a [i32], &'a [[i8; 4]]);

fn pair(mask: u32, flags: &[u32], channels: [Side<'_>; 2]) -> Vec<u8> {
    let mut w = Writer::default();
    w.put(1, 3).put(0, 4).put(1, 1);
    w.put(0, 1)
        .put(0, 2)
        .put(0, 1)
        .put(2, 6)
        .put(0, 1)
        .put(mask, 2);
    for &f in flags {
        w.put(f, 1);
    }
    for (books, values, lines) in channels {
        w.put(170, 8);
        for &b in books {
            w.section(b, 1, false);
        }
        let mut first_noise = true;
        for (&b, &v) in books.iter().zip(values) {
            match b {
                0 => {}
                13 if first_noise => {
                    w.put(v as u32, 9);
                    first_noise = false;
                }
                _ => {
                    w.sf(v as i8);
                }
            }
        }
        w.put(0, 3);
        for &l in lines {
            w.book1(l);
        }
    }
    w.put(7, 3);
    w.bytes()
}

#[test]
fn mid_side_and_intensity() {
    let mut d = Decoder::new(48000, 2).unwrap();
    let u = 2f32.powf(-30.0 / 4.0);
    // M/S on band 1 only: left = M + S, right = M - S there.
    let m = [[1, 0, 0, 0], [1, 0, 0, 0]];
    let s = [[0, 1, 0, 0], [0, 1, 0, 0]];
    d.decode(&pair(
        1,
        &[0, 1],
        [(&[1, 1], &[0, 0], &m), (&[1, 1], &[0, 0], &s)],
    ))
    .unwrap();
    let scaled = |c| {
        spectrum(&d, c)[..6]
            .iter()
            .map(|x| x / u)
            .collect::<Vec<f32>>()
    };
    assert_eq!(scaled(0), [1.0, 0.0, 0.0, 0.0, 1.0, 1.0]);
    assert_eq!(scaled(1), [0.0, 1.0, 0.0, 0.0, 1.0, -1.0]);
    // Intensity in band 1 at position 4: half the left, negated by book 14, and again by the
    // band's flag; with mask 2 every band's flag is set.
    for (mask, flags, book, sign) in [
        (0, &[][..], 15, 1.0),
        (0, &[], 14, -1.0),
        (1, &[0, 1], 14, 1.0),
        (2, &[], 15, -1.0),
    ] {
        let right: Side<'_> = (&[0, book], &[0, 4], &[]);
        d.decode(&pair(mask, flags, [(&[1, 1], &[0, 0], &m), right]))
            .unwrap();
        assert_eq!(spectrum(&d, 1)[4] / u, 0.5 * sign, "{mask} {book}");
    }
}

#[test]
fn noise_bands_have_their_energy() {
    // Noise starts at 170 + 300 - 256 = 214 in band 1 (4 lines): energy 2^((214 - 190) / 2).
    let mut d = Decoder::new(48000, 2).unwrap();
    let noise: Side<'_> = (&[0, 13], &[0, 300], &[]);
    d.decode(&pair(0, &[], [noise, noise])).unwrap();
    for c in 0..2 {
        let e: f32 = spectrum(&d, c)[4..8].iter().map(|x| x * x).sum();
        assert!((e / 2f32.powi(12) - 1.0).abs() < 1e-5);
    }
    // Each channel draws its own noise.
    assert_ne!(spectrum(&d, 0)[4..8], spectrum(&d, 1)[4..8]);
}
