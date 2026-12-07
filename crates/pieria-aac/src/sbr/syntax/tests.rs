use super::*;
use crate::tables::{
    BALANCE_1_5_FREQUENCY, BALANCE_3_FREQUENCY, BALANCE_3_TIME, ENVELOPE_1_5_FREQUENCY,
    ENVELOPE_3_FREQUENCY, ENVELOPE_3_TIME, NOISE_BALANCE_TIME, NOISE_FREQUENCY,
    NOISE_FREQUENCY_UNREAD, NOISE_TIME,
};
use crate::testing::Writer;

/// 24000 Hz, the core rate of the measurements.
const RATE: usize = 6;

fn code(w: &mut Writer, book: &[(u32, u8, i8)], v: i8) {
    let &(c, l, _) = book.iter().find(|e| e.2 == v).unwrap();
    w.code(c, l);
}

/// A header at start 8, stop 8: 12 high bands, 6 low, and with noise bands 2, 3 noise bands.
fn header(w: &mut Writer, three_db: bool, extra1: Option<[u32; 3]>, extra2: Option<[u32; 4]>) {
    w.put(1, 1)
        .put(u32::from(three_db), 1)
        .put(8, 4)
        .put(8, 4)
        .put(0, 3)
        .put(0, 2);
    w.put(u32::from(extra1.is_some()), 1)
        .put(u32::from(extra2.is_some()), 1);
    if let Some([fs, alter, nb]) = extra1 {
        w.put(fs, 2).put(alter, 1).put(nb, 2);
    }
    if let Some([lb, lg, interp, smooth]) = extra2 {
        w.put(lb, 2).put(lg, 2).put(interp, 1).put(smooth, 1);
    }
}

fn zeros(w: &mut Writer, n: usize) {
    for _ in 0..n {
        w.put(0, 1);
    }
}

/// The payload's bytes, its extension type first, padded to whole bytes.
fn payload(body: impl FnOnce(&mut Writer)) -> Vec<u8> {
    let mut w = Writer::default();
    w.put(13, 4);
    body(&mut w);
    w.bytes()
}

/// Values across frequency: the raw first value, then the steps.
fn across_frequency(w: &mut Writer, book: &[(u32, u8, i8)], raw: u32, values: &[i8]) {
    w.put(values[0] as u32, raw);
    for v in &values[1..] {
        code(w, book, *v);
    }
}

fn across_time(w: &mut Writer, book: &[(u32, u8, i8)], values: &[i8]) {
    for v in values {
        code(w, book, *v);
    }
}

const LEVELS: [i8; 12] = [20, 1, -1, 2, -2, 3, 0, 0, -3, 4, -4, 5];
const STEPS: [i8; 12] = [0, 1, -1, 2, -2, 3, -3, 4, -4, 5, -5, 6];
const NOISE_VALUES: [i8; 3] = [9, 2, -1];
const NOISE_STEPS: [i8; 3] = [1, -2, 3];

/// One channel's data after its grid: two envelopes of high resolution, the second across
/// time, two noise envelopes, the second across time; inverse filtering 1, 2, 3; sinusoids in
/// bands 0 and 11.
fn two_envelopes(w: &mut Writer, three_db: bool) {
    w.put(0b01, 2).put(0b01, 2);
    w.put(1, 2).put(2, 2).put(3, 2);
    let (raw, f, t) = if three_db {
        (6, &ENVELOPE_3_FREQUENCY[..], &ENVELOPE_3_TIME[..])
    } else {
        (
            7,
            &ENVELOPE_1_5_FREQUENCY[..],
            &crate::tables::ENVELOPE_1_5_TIME[..],
        )
    };
    across_frequency(w, f, raw, &LEVELS);
    across_time(w, t, &STEPS);
    across_frequency(w, &NOISE_FREQUENCY, 5, &NOISE_VALUES);
    across_time(w, &NOISE_TIME, &NOISE_STEPS);
    w.put(1, 1).put(0b1000_0000_0001, 12);
}

fn check_two_envelopes(c: &Channel) {
    assert_eq!(c.envelope_time[..2], [false, true]);
    assert_eq!(c.noise_time, [false, true]);
    assert_eq!(c.inverse_filtering[..3], [1, 2, 3]);
    assert_eq!(c.envelopes[0][..12], LEVELS);
    assert_eq!(c.envelopes[1][..12], STEPS);
    assert_eq!(c.noise[0][..3], NOISE_VALUES);
    assert_eq!(c.noise[1][..3], NOISE_STEPS);
    assert!(c.has_sinusoids);
    let flagged: Vec<usize> = (0..12).filter(|&b| c.sinusoids[b]).collect();
    assert_eq!(flagged, [0, 11]);
}

#[test]
fn a_single_channel() {
    let data = payload(|w| {
        header(w, true, Some([2, 1, 2]), Some([1, 0, 1, 0]));
        w.put(0, 1);
        w.put(0, 2).put(1, 2).put(1, 1);
        two_envelopes(w, true);
        w.put(0, 1);
    });
    let p = read(&data, false, RATE, &mut None).unwrap();
    let setup = p.setup.unwrap();
    assert!(setup.header.three_db);
    assert_eq!(setup.bands.high().len(), 13);
    assert_eq!(setup.bands.noise().len(), 4);
    let adjust = setup.header.adjust;
    assert_eq!(
        (
            adjust.limiter_bands,
            adjust.limiter_gains,
            adjust.interpolation,
            adjust.smoothing
        ),
        (1, 0, true, true)
    );
    assert_eq!(p.count, 1);
    assert_eq!(p.channels[0].grid.envelopes, 2);
    assert_eq!(p.channels[0].grid.high_resolution[..2], [true, true]);
    check_two_envelopes(&p.channels[0]);
    assert!(!p.extended);
    assert!(p.left < 8, "{}", p.left);
    // The next frame, without a header, reads with this one's setup.
    let next = payload(|w| {
        w.put(0, 1).put(0, 1);
        w.put(0, 2).put(1, 2).put(1, 1);
        two_envelopes(w, true);
        w.put(1, 1).put(0xff, 8);
    });
    let q = read(&next, false, RATE, &mut Some(setup)).unwrap();
    assert!(q.setup.is_none());
    check_two_envelopes(&q.channels[0]);
    assert!(q.extended);
    assert_eq!(read(&next, false, RATE, &mut None).ok(), None);
}

/// The header's defaults, and the reserved bits after the first flag: 4 in a single
/// channel, 8 in a pair, whatever they hold.
#[test]
fn defaults_and_reserved_bits() {
    let data = payload(|w| {
        header(w, false, None, None);
        w.put(1, 1).put(0xf, 4);
        w.put(0, 2).put(1, 2).put(1, 1);
        two_envelopes(w, false);
        w.put(0, 1);
    });
    let p = read(&data, false, RATE, &mut None).unwrap();
    let h = p.setup.unwrap().header;
    assert_eq!(
        (
            h.bands.frequency_scale,
            h.bands.alter_scale,
            h.bands.noise_bands
        ),
        (2, true, 2)
    );
    let a = h.adjust;
    assert_eq!(
        (
            a.limiter_bands,
            a.limiter_gains,
            a.interpolation,
            a.smoothing
        ),
        (2, 2, true, false)
    );
    check_two_envelopes(&p.channels[0]);
    assert!(p.left < 8);
}

/// One envelope in a fixed grid is in 1.5 dB steps under a 3 dB header; in the other classes
/// it follows the header.
#[test]
fn one_envelope_steps() {
    for class in 0..4u32 {
        let data = payload(|w| {
            header(w, true, None, None);
            w.put(0, 1).put(class, 2);
            match class {
                0 => w.put(0, 2).put(0, 1),
                3 => w
                    .put(0, 2)
                    .put(0, 2)
                    .put(0, 2)
                    .put(0, 2)
                    .put(0, 1)
                    .put(0, 1),
                _ => w.put(0, 2).put(0, 2).put(0, 1).put(0, 1),
            };
            w.put(0, 2).put(0, 6);
            let (raw, book) = if class == 0 {
                (7, &ENVELOPE_1_5_FREQUENCY[..])
            } else {
                (6, &ENVELOPE_3_FREQUENCY[..])
            };
            across_frequency(w, book, raw, &[40, 1, -1, 2, -2, 0]);
            across_frequency(w, &NOISE_FREQUENCY, 5, &NOISE_VALUES);
            w.put(0, 1).put(0, 1);
        });
        let p = read(&data, false, RATE, &mut None).unwrap();
        let c = &p.channels[0];
        assert_eq!(c.grid.class, class as u8);
        assert_eq!(c.grid.envelopes, 1);
        assert_eq!(c.envelopes[0][..6], [40, 1, -1, 2, -2, 0], "{class}");
        assert_eq!(c.noise[0][..3], NOISE_VALUES);
        assert!(p.left < 8, "class {class}: {}", p.left);
    }
}

/// The grid fields of classes 1 to 3; class 1 sends the resolutions last envelope first.
#[test]
fn variable_grids() {
    /// The class, its 2-bit fields after the class (value, width), envelopes and pointer bits.
    type Case = (u32, &'static [(u32, u32)], usize, u32);
    let cases: [Case; 3] = [
        (1, &[(3, 2), (2, 2), (1, 2), (2, 2)], 3, 2),
        (2, &[(1, 2), (3, 2), (0, 2), (1, 2), (2, 2)], 4, 3),
        (
            3,
            &[
                (2, 2),
                (1, 2),
                (2, 2),
                (2, 2),
                (0, 2),
                (1, 2),
                (2, 2),
                (3, 2),
            ],
            5,
            3,
        ),
    ];
    for (class, fields, n, pointer_bits) in cases {
        let data = payload(|w| {
            header(w, true, None, None);
            w.put(0, 1).put(class, 2);
            for &(v, width) in fields {
                w.put(v, width);
            }
            w.put(1, pointer_bits);
            // Resolutions as sent: high for the first sent only.
            w.put(1, 1).put(0, n as u32 - 1);
            w.put(0, n as u32 + 2).put(0, 6);
            // Raw values of 0 and all-zeros codewords, 1 bit each in 3 dB steps: one envelope
            // of 12 bands and the others of 6.
            zeros(w, 6 * n + 11 + 5 * (n - 1));
            for _ in 0..2 {
                across_frequency(w, &NOISE_FREQUENCY, 5, &NOISE_VALUES);
            }
            w.put(0, 1).put(0, 1);
        });
        let p = read(&data, false, RATE, &mut None).unwrap();
        let g = p.channels[0].grid;
        assert_eq!((g.class, g.envelopes, g.pointer), (class as u8, n, 1));
        let high: Vec<usize> = (0..n).filter(|&e| g.high_resolution[e]).collect();
        assert_eq!(high, [if class == 1 { n - 1 } else { 0 }], "class {class}");
        match class {
            1 => assert_eq!((g.end, g.from_start, &g.steps[..2]), (3, 0, &[1, 2][..])),
            2 => assert_eq!(
                (g.start, g.from_start, &g.steps[..3]),
                (1, 3, &[0, 1, 2][..])
            ),
            _ => assert_eq!(
                (g.start, g.end, g.from_start, &g.steps[..4]),
                (2, 1, 2, &[0, 1, 2, 3][..])
            ),
        }
        assert_eq!(p.channels[0].noise[1][..3], NOISE_VALUES);
        assert!(p.left < 8, "class {class}: {}", p.left);
    }
}

/// A pair coded apart: each field for both channels before the next.
#[test]
fn a_pair_apart() {
    let data = payload(|w| {
        header(w, true, None, None);
        w.put(1, 1).put(0xa5, 8).put(0, 1);
        w.put(0, 2)
            .put(1, 2)
            .put(1, 1)
            .put(0, 2)
            .put(0, 2)
            .put(0, 1);
        w.put(0b01, 2).put(0b01, 2).put(0, 1).put(0, 1);
        w.put(1, 2)
            .put(2, 2)
            .put(3, 2)
            .put(3, 2)
            .put(3, 2)
            .put(3, 2);
        across_frequency(w, &ENVELOPE_3_FREQUENCY, 6, &LEVELS);
        across_time(w, &ENVELOPE_3_TIME, &STEPS);
        across_frequency(w, &ENVELOPE_1_5_FREQUENCY, 7, &[50, 1, 2, 3, 4, 5]);
        across_frequency(w, &NOISE_FREQUENCY, 5, &NOISE_VALUES);
        across_time(w, &NOISE_TIME, &NOISE_STEPS);
        across_frequency(w, &NOISE_FREQUENCY, 5, &[4, 0, 1]);
        w.put(1, 1).put(0b1000_0000_0001, 12).put(0, 1);
        w.put(0, 1);
    });
    let p = read(&data, true, RATE, &mut None).unwrap();
    assert!(!p.coupled);
    assert_eq!(p.count, 2);
    check_two_envelopes(&p.channels[0]);
    let second = &p.channels[1];
    assert_eq!(second.grid.envelopes, 1);
    assert_eq!(second.inverse_filtering[..3], [3, 3, 3]);
    assert_eq!(second.envelopes[0][..6], [50, 1, 2, 3, 4, 5]);
    assert_eq!(second.noise[0][..3], [4, 0, 1]);
    assert!(!second.has_sinusoids);
    assert!(p.left < 8, "{}", p.left);
}

/// A coupled pair: one grid and one set of inverse filtering modes, the second channel's
/// envelopes and noise floors as balances.
#[test]
fn a_coupled_pair() {
    for three_db in [true, false] {
        let data = payload(|w| {
            header(w, three_db, None, None);
            w.put(0, 1).put(1, 1);
            w.put(0, 2).put(1, 2).put(1, 1);
            w.put(0b01, 2).put(0b01, 2).put(0b01, 2).put(0b01, 2);
            w.put(1, 2).put(2, 2).put(3, 2);
            let (raw, f, t) = if three_db {
                (6, &ENVELOPE_3_FREQUENCY[..], &ENVELOPE_3_TIME[..])
            } else {
                (
                    7,
                    &ENVELOPE_1_5_FREQUENCY[..],
                    &crate::tables::ENVELOPE_1_5_TIME[..],
                )
            };
            across_frequency(w, f, raw, &LEVELS);
            across_time(w, t, &STEPS);
            across_frequency(w, &NOISE_FREQUENCY, 5, &NOISE_VALUES);
            across_time(w, &NOISE_TIME, &NOISE_STEPS);
            let balances = [6, 1, -1, 2, -2, 3, -3, 4, -4, 5, -5, 0];
            if three_db {
                across_frequency(w, &BALANCE_3_FREQUENCY, 5, &balances);
                across_time(w, &BALANCE_3_TIME, &STEPS);
            } else {
                across_frequency(w, &BALANCE_1_5_FREQUENCY, 6, &balances);
                across_time(w, &crate::tables::BALANCE_1_5_TIME, &STEPS);
            }
            across_frequency(w, &BALANCE_3_FREQUENCY, 5, &[6, 5, -5]);
            across_time(w, &NOISE_BALANCE_TIME, &[1, -1, 0]);
            w.put(0, 1).put(1, 1).put(0b1000_0000_0001, 12);
            w.put(0, 1);
        });
        let p = read(&data, true, RATE, &mut None).unwrap();
        assert!(p.coupled);
        let [first, second] = &p.channels;
        assert_eq!(first.envelopes[0][..12], LEVELS);
        assert_eq!(second.grid, first.grid);
        assert_eq!(second.inverse_filtering[..3], [1, 2, 3]);
        assert_eq!(second.envelopes[0][..3], [6, 1, -1]);
        assert_eq!(second.envelopes[1][..12], STEPS);
        assert_eq!(second.noise[0][..3], [6, 5, -5]);
        assert_eq!(second.noise[1][..3], [1, -1, 0]);
        assert!(!first.has_sinusoids && second.has_sinusoids);
        assert!(p.left < 8, "{}", p.left);
    }
}

/// Extension type 14 starts with 10 bits ffmpeg doesn't check.
#[test]
fn a_check_value() {
    let mut w = Writer::default();
    w.put(14, 4).put(0x2a5, 10);
    header(&mut w, true, None, None);
    w.put(0, 1).put(0, 2).put(1, 2).put(1, 1);
    two_envelopes(&mut w, true);
    w.put(0, 1);
    let p = read(&w.bytes(), false, RATE, &mut None).unwrap();
    check_two_envelopes(&p.channels[0]);
}

#[test]
fn refusals() {
    let invalid = |data: &[u8]| {
        matches!(
            read(data, false, RATE, &mut None),
            Err(Error::Invalid { .. })
        )
    };
    // Eight envelopes in a fixed grid, six in a variable one.
    let eight = payload(|w| {
        header(w, true, None, None);
        w.put(0, 1).put(0, 2).put(3, 2).put(1, 1);
        zeros(w, 200);
    });
    assert!(invalid(&eight));
    let six = payload(|w| {
        header(w, true, None, None);
        w.put(0, 1).put(3, 2).put(0, 4).put(3, 2).put(2, 2);
        zeros(w, 200);
    });
    assert!(invalid(&six));
    // A noise floor codeword ffmpeg refuses.
    let unread = payload(|w| {
        header(w, true, None, None);
        w.put(0, 1)
            .put(0, 2)
            .put(0, 2)
            .put(0, 1)
            .put(0, 2)
            .put(0, 6);
        across_frequency(w, &ENVELOPE_1_5_FREQUENCY, 7, &[40, 0, 0, 0, 0, 0]);
        w.put(9, 5);
        let (c, l) = NOISE_FREQUENCY_UNREAD[0];
        w.code(c, l);
        zeros(w, 20);
    });
    assert!(invalid(&unread));
    // Another extension type; data running past the element.
    assert!(invalid(&[0xd0 - 0x10]));
    let short = payload(|w| {
        header(w, true, None, None);
        w.put(0, 1).put(0, 2).put(1, 2).put(1, 1);
    });
    assert!(matches!(
        read(&short, false, RATE, &mut None),
        Err(Error::Truncated { .. })
    ));
}

/// A single channel's frame of two envelopes, laid out for `noise_bands` noise bands, every
/// value across frequency.
fn plain_frame(w: &mut Writer, noise_bands: usize) {
    w.put(0, 1).put(0, 2).put(1, 2).put(1, 1);
    w.put(0b00, 2).put(0b00, 2);
    for b in 0..noise_bands {
        w.put(3 - b as u32 % 4, 2);
    }
    for _ in 0..2 {
        across_frequency(w, &ENVELOPE_3_FREQUENCY, 6, &LEVELS);
    }
    for _ in 0..2 {
        across_frequency(w, &NOISE_FREQUENCY, 5, &[9, 1, -1, 2][..noise_bands]);
    }
    w.put(0, 1).put(0, 1);
}

/// ffmpeg decodes no SBR after a frame it refuses until a header comes, and the refused
/// frame's own header leaves no trace (`aac-sbr-syntax.md`, "After a refused frame").
#[test]
fn a_refused_frame_clears_the_setup() {
    // A: a bare header, 3 noise bands.
    let a = payload(|w| {
        header(w, true, None, None);
        plain_frame(w, 3);
    });
    let mut setup = None;
    read(&a, false, RATE, &mut setup).unwrap();
    let first = setup.unwrap();
    assert_eq!(first.bands.noise().len(), 4);
    // B: a header of 4 noise bands, then eight envelopes, which ffmpeg refuses.
    let b = payload(|w| {
        header(w, true, Some([2, 1, 3]), None);
        w.put(0, 1).put(0, 2).put(3, 2).put(1, 1);
        zeros(w, 200);
    });
    assert!(read(&b, false, RATE, &mut setup).is_err());
    assert_eq!(setup, None);
    // C: no header, laid out for B's 4 noise bands: refused, as ffmpeg decodes it without
    // SBR, and so is a frame laid out for A's.
    let c = payload(|w| {
        w.put(0, 1);
        plain_frame(w, 4);
    });
    assert!(read(&c, false, RATE, &mut setup).is_err());
    let after = payload(|w| {
        w.put(0, 1);
        plain_frame(w, 3);
    });
    assert!(read(&after, false, RATE, &mut setup).is_err());
    assert_eq!(setup, None);
    // The next header brings SBR back, and later frames read with it.
    let again = payload(|w| {
        header(w, true, Some([2, 1, 3]), None);
        plain_frame(w, 4);
    });
    let p = read(&again, false, RATE, &mut setup).unwrap();
    assert_eq!(p.channels[0].inverse_filtering[..4], [3, 2, 1, 0]);
    assert_eq!(p.channels[0].noise[1][..4], [9, 1, -1, 2]);
    let q = read(&c, false, RATE, &mut setup).unwrap();
    assert_eq!(q.channels[0].envelopes[1][..12], LEVELS);
    assert_eq!(setup.unwrap().bands.noise().len(), 5);
    // A frame refused without a header clears the setup too.
    let headerless = payload(|w| {
        w.put(0, 1).put(0, 1).put(0, 2).put(3, 2).put(1, 1);
        zeros(w, 200);
    });
    assert!(read(&headerless, false, RATE, &mut setup).is_err());
    assert_eq!(setup, None);
    // Another extension type isn't SBR data, and leaves the setup alone.
    let mut kept = Some(first);
    assert!(read(&[0xc0], false, RATE, &mut kept).is_err());
    assert_eq!(kept, Some(first));
}

/// A single channel's frame of one envelope whose noise floor's raw value is `raw`.
fn noise_raw(raw: u32) -> Vec<u8> {
    payload(|w| {
        header(w, true, None, None);
        w.put(0, 1).put(0, 2).put(0, 2).put(0, 1);
        w.put(0, 2).put(0, 6);
        across_frequency(w, &ENVELOPE_1_5_FREQUENCY, 7, &[40, 0, 0, 0, 0, 0]);
        w.put(raw, 5).put(0, 2).put(0, 2);
        w.put(0, 1).put(0, 1);
    })
}

/// A coupled pair's frame of one envelope whose noise floor balance's raw value is `raw`.
fn balance_raw(raw: u32) -> Vec<u8> {
    payload(|w| {
        header(w, true, None, None);
        w.put(0, 1).put(1, 1);
        w.put(0, 2).put(0, 2).put(0, 1);
        w.put(0, 2).put(0, 2).put(0, 6);
        across_frequency(w, &ENVELOPE_1_5_FREQUENCY, 7, &[40, 0, 0, 0, 0, 0]);
        across_frequency(w, &NOISE_FREQUENCY, 5, &[9, 0, 0]);
        across_frequency(w, &BALANCE_1_5_FREQUENCY, 6, &[12, 0, 0, 0, 0, 0]);
        across_frequency(w, &BALANCE_3_FREQUENCY, 5, &[raw as i8, 0, 0]);
        w.put(0, 1).put(0, 1).put(0, 1);
    })
}

#[test]
fn raw_values_ffmpeg_refuses() {
    let refused = |data: &[u8], pair| {
        matches!(
            read(data, pair, RATE, &mut None),
            Err(Error::Invalid {
                what: "an SBR raw value ffmpeg refuses",
                ..
            })
        )
    };
    let p = read(&noise_raw(30), false, RATE, &mut None).unwrap();
    assert_eq!(p.channels[0].noise[0][..3], [30, 0, 0]);
    assert!(p.left < 8, "{}", p.left);
    assert!(refused(&noise_raw(31), false));
    let p = read(&balance_raw(15), true, RATE, &mut None).unwrap();
    assert!(p.coupled);
    assert_eq!(p.channels[1].noise[0][..3], [15, 0, 0]);
    assert!(p.left < 8, "{}", p.left);
    for raw in [16, 31] {
        assert!(refused(&balance_raw(raw), true), "{raw}");
    }
}

/// Headers ffmpeg refuses that `Bands` takes: a range of more copies than SBR takes, and more
/// than five noise bands (`aac-sbr-patches.md`, `aac-sbr-syntax.md`).
#[test]
fn headers_ffmpeg_refuses() {
    let make = |start, stop, alter_scale, noise_bands| {
        let bands = BandSettings {
            start,
            stop,
            crossover: 0,
            frequency_scale: 0,
            alter_scale,
            noise_bands,
        };
        let adjust = AdjustSettings {
            limiter_bands: 2,
            limiter_gains: 2,
            interpolation: true,
            smoothing: false,
        };
        assert!(Bands::new(RATE, &bands).is_ok());
        Setup::new(
            RATE,
            Header {
                three_db: true,
                bands,
                adjust,
            },
        )
    };
    assert!(make(0, 7, true, 0).is_err());
    assert_eq!(make(0, 0, false, 3).unwrap().bands.noise().len(), 6);
    assert!(make(0, 2, false, 3).is_err());
}

/// Every SBR payload of AudioToolbox's HE-AAC files reads to within its fill element's last
/// byte, with the setup of the last header.
#[test]
fn apple_frames() {
    use crate::Decoder;
    use crate::bits::Bits;
    use pieria_headers::aac::{SAMPLE_RATES, parse_adts};
    let files: [&[u8]; 4] = [
        include_bytes!("../../../tests/files/at-he-mono-44k-chirp.aac"),
        include_bytes!("../../../tests/files/at-he-stereo-48k-clicks.aac"),
        include_bytes!("../../../tests/files/at-he-stereo-32k-noise.aac"),
        include_bytes!("../../../tests/files/at-he-stereo-24k-sine.aac"),
    ];
    let (mut read_count, mut classes, mut coupled, mut headers) = (0, [0; 4], 0, 0);
    for data in files {
        let first = parse_adts(data).unwrap();
        let mut decoder = Decoder::from_adts(&first).unwrap();
        let rate = SAMPLE_RATES
            .iter()
            .position(|&r| r == first.sample_rate)
            .unwrap();
        let mut setup = None;
        let mut at = 0;
        while at < data.len() {
            let h = parse_adts(&data[at..]).unwrap();
            let frame = &data[at + h.header_size..at + h.frame_length];
            decoder.read_frame(&mut Bits::new(frame)).unwrap();
            for fill in decoder.sbr_data() {
                let p = read(&fill.bytes[..fill.len], fill.pair, rate, &mut setup).unwrap();
                assert!(p.left < 8, "{} bits left", p.left);
                headers += usize::from(p.setup.is_some());
                for c in &p.channels[..p.count] {
                    classes[usize::from(c.grid.class)] += 1;
                }
                coupled += usize::from(p.coupled);
                read_count += 1;
            }
            at += h.frame_length;
        }
    }
    assert!(read_count > 20, "{read_count}");
    assert!(headers >= 4, "{headers}");
    println!("frames {read_count}, classes {classes:?}, coupled {coupled}");
}

/// A pair's data that ends right after the inverse filtering modes is refused, but its modes
/// still read, as ffmpeg keeps them (`aac-sbr-invf.md`).
#[test]
fn a_pairs_modes_read_without_the_rest() {
    let data = payload(|w| {
        header(w, true, None, None);
        w.put(0, 1).put(0, 1);
        // Class 1 of one envelope from 0 to 34, then class 0 of four envelopes.
        w.put(0b01, 2).put(1, 2).put(0, 2).put(0, 1).put(1, 1);
        w.put(0, 2).put(0b10, 2).put(1, 1);
        zeros(w, 2 + 6);
        for mode in [1, 2, 3, 3, 0, 2] {
            w.put(mode, 2);
        }
    });
    assert_eq!(data.len(), 7);
    assert!(read(&data, true, RATE, &mut None).is_err());
    let p = read_modes(&data, true, RATE, None).unwrap();
    assert_eq!(p.channels[0].inverse_filtering[..3], [1, 2, 3]);
    assert_eq!(p.channels[1].inverse_filtering[..3], [3, 0, 2]);
    assert_eq!(p.channels[1].grid.envelopes, 4);
    assert!(read_modes(&data[..6], true, RATE, None).is_none());
}
