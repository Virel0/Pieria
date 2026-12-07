use super::*;
use crate::tables::{
    PS_ICC_FREQUENCY, PS_ICC_TIME, PS_IID_COARSE_FREQUENCY, PS_IID_COARSE_TIME, PS_IPD_FREQUENCY,
    PS_OPD_FREQUENCY,
};
use crate::testing::Writer;

/// The codeword of `value` in `book`.
fn code(w: &mut Writer, book: &[(u32, u8, i8)], value: i8) {
    let &(c, len, _) = book.iter().find(|e| e.2 == value).unwrap();
    w.code(c, len);
}

/// Values across frequency: the steps between neighbours, the first from 0.
fn across_frequency(w: &mut Writer, book: &[(u32, u8, i8)], values: &[i8], modulo: bool) {
    w.put(0, 1);
    let mut last = 0;
    for &v in values {
        let step = if modulo {
            (v - last).rem_euclid(8)
        } else {
            v - last
        };
        code(w, book, step);
        last = v;
    }
}

/// Reads one frame of bits `w` holds, its whole length given to it.
fn read(reader: &mut Reader, w: &Writer) -> Result<Frame, Error> {
    reader.read(&w.bytes(), 0, w.len())
}

/// A header: IID and ICC modes (None: off), the extension flag, then the frame class and the
/// 2-bit envelope field.
fn header(w: &mut Writer, iid: Option<u32>, icc: Option<u32>, ext: bool, class: u32, field: u32) {
    w.put(1, 1);
    for mode in [iid, icc] {
        match mode {
            Some(m) => w.put(1, 1).put(m, 3),
            None => w.put(0, 1),
        };
    }
    w.put(u32::from(ext), 1).put(class, 1).put(field, 2);
}

#[test]
fn a_frame_with_every_part() {
    let iid: Vec<i8> = (0..20).map(|b| (b % 15) as i8 - 7).collect();
    let icc: Vec<i8> = (0..20).map(|b| (b % 8) as i8).collect();
    let ipd: Vec<i8> = (0..11).map(|b| (b * 3 % 8) as i8).collect();
    let opd: Vec<i8> = (0..11).map(|b| (b * 5 % 8) as i8).collect();
    let mut w = Writer::default();
    header(&mut w, Some(1), Some(1), true, 0, 1);
    across_frequency(&mut w, &PS_IID_COARSE_FREQUENCY, &iid, false);
    across_frequency(&mut w, &PS_ICC_FREQUENCY, &icc, false);
    let mut ext = Writer::default();
    ext.put(0, 2).put(1, 1);
    across_frequency(&mut ext, &PS_IPD_FREQUENCY, &ipd, true);
    across_frequency(&mut ext, &PS_OPD_FREQUENCY, &opd, true);
    ext.put(0, 1);
    let bytes = ext.len().div_ceil(8);
    w.put(bytes as u32, 4);
    for b in ext.bytes() {
        w.put(u32::from(b), 8);
    }
    let mut reader = Reader::new();
    let f = read(&mut reader, &w).unwrap();
    assert_eq!((f.envelopes, f.held(), f.appended), (1, 1, false));
    assert_eq!(
        (f.iid_bands(), f.icc_bands(), f.phase_bands()),
        (20, 20, 11)
    );
    assert_eq!(f.phases, Phases::Read);
    assert_eq!(&f.values[0].iid[..20], &iid[..]);
    assert_eq!(&f.values[0].icc[..20], &icc[..]);
    assert_eq!(&f.values[0].ipd[..11], &ipd[..]);
    assert_eq!(&f.values[0].opd[..11], &opd[..]);
    assert_eq!(f.bits, w.len());
    // The same values again, across time, without a header and without IPD/OPD: every step
    // zero, and the phases kept.
    let mut w = Writer::default();
    w.put(0, 1).put(0, 1).put(1, 2).put(1, 1);
    for _ in 0..20 {
        code(&mut w, &PS_IID_COARSE_TIME, 0);
    }
    w.put(1, 1);
    for _ in 0..20 {
        code(&mut w, &PS_ICC_TIME, 0);
    }
    w.put(0, 4);
    let again = read(&mut reader, &w).unwrap();
    assert_eq!(again.phases, Phases::Kept);
    assert_eq!(again.values, f.values);
}

#[test]
fn refusals() {
    // Data before any header.
    let mut w = Writer::default();
    w.put(0, 1).put(0, 1).put(1, 2).put(0, 1);
    for _ in 0..10 {
        code(&mut w, &PS_IID_COARSE_FREQUENCY, 0);
    }
    assert!(read(&mut Reader::new(), &w).is_err());
    // Modes 6 and 7.
    for mode in [6, 7] {
        let mut w = Writer::default();
        header(&mut w, Some(mode), None, false, 0, 1);
        w.put(0, 32).put(0, 32);
        assert!(read(&mut Reader::new(), &w).is_err());
    }
    // Borders that fall; equal ones are taken.
    for (borders, ok) in [([9, 8], false), ([8, 8], true)] {
        let mut w = Writer::default();
        header(&mut w, Some(0), None, false, 1, 1);
        for b in borders {
            w.put(b, 5);
        }
        for _ in 0..2 {
            across_frequency(&mut w, &PS_IID_COARSE_FREQUENCY, &[0; 10], false);
        }
        assert_eq!(read(&mut Reader::new(), &w).is_ok(), ok);
    }
    // An IID value of 8 in a coarse mode.
    let mut w = Writer::default();
    header(&mut w, Some(0), None, false, 0, 1);
    across_frequency(
        &mut w,
        &PS_IID_COARSE_FREQUENCY,
        &[7, 7, 7, 7, 7, 7, 7, 7, 7, 8],
        false,
    );
    let mut reader = Reader::new();
    assert!(read(&mut reader, &w).is_err());
    // After a refused frame, frames without a header are refused too.
    let mut w = Writer::default();
    w.put(0, 1).put(0, 1).put(1, 2);
    across_frequency(&mut w, &PS_IID_COARSE_FREQUENCY, &[1; 10], false);
    assert!(read(&mut reader, &w).is_err());
    // Data past its extension's bits.
    let mut w = Writer::default();
    header(&mut w, Some(0), None, false, 0, 1);
    across_frequency(&mut w, &PS_IID_COARSE_FREQUENCY, &[1; 10], false);
    let bytes = w.bytes();
    assert!(Reader::new().read(&bytes, 0, w.len() - 1).is_err());
    assert!(Reader::new().read(&bytes, 0, w.len()).is_ok());
}

/// One frame of pairs.txt: its length in bits, then its bits in hexadecimal.
fn frame_bytes(s: &str) -> (Vec<u8>, usize) {
    let (len, hex) = s.split_once(':').unwrap();
    let bytes = (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
        .collect();
    (bytes, len.parse().unwrap())
}

/// What a frame decodes to, as far as ffmpeg's output can tell: refused, or the rows it holds
/// within each kind's bands, and its coded borders.
fn view(f: Result<Frame, Error>) -> Option<(usize, Vec<i8>, [u8; MAX_CODED])> {
    let f = f.ok()?;
    let mut values = Vec::new();
    for row in &f.values[..f.held()] {
        values.extend_from_slice(&row.iid[..f.iid_bands()]);
        values.extend_from_slice(&row.icc[..f.icc_bands()]);
        values.extend_from_slice(&row.ipd[..f.phase_bands()]);
        values.extend_from_slice(&row.opd[..f.phase_bands()]);
    }
    let borders = if f.coded_borders {
        f.borders
    } else {
        [0; MAX_CODED]
    };
    Some((f.held(), values, borders))
}

/// Frame sequences ffmpeg decodes to the same samples read to the same values, and those it
/// decodes to different samples read to different values (pairs.txt, written by
/// tables/ps_layout_measure.py).
#[test]
fn ffmpegs_pairs() {
    let text = include_str!("pairs.txt");
    let (mut same, mut differ) = (0, 0);
    for line in text.lines().filter(|l| !l.starts_with('#')) {
        let (verdict, rest) = line.split_once(' ').unwrap();
        let (a, b) = rest.split_once(" | ").unwrap();
        let decode = |frames: &str| {
            let mut reader = Reader::new();
            frames
                .split(',')
                .map(|f| {
                    let (bytes, len) = frame_bytes(f);
                    view(reader.read(&bytes, 0, len))
                })
                .collect::<Vec<_>>()
        };
        let (va, vb) = (decode(a), decode(b));
        if verdict == "same" {
            assert_eq!(va, vb, "{line}");
            same += 1;
        } else {
            assert_ne!(va, vb, "{line}");
            differ += 1;
        }
    }
    assert!(same >= 90 && differ >= 20, "{same} {differ}");
}

/// Every parametric stereo payload of AudioToolbox's HE-AACv2 file reads to within its
/// extension's last byte.
#[test]
fn apple_frames() {
    use crate::Decoder;
    use crate::bits::Bits;
    use crate::sbr::{parametric_stereo, read as read_sbr};
    use pieria_headers::aac::{SAMPLE_RATES, parse_adts};
    let data: &[u8] = include_bytes!("../../../tests/files/at-hev2-stereo-44k-sine.aac");
    let first = parse_adts(data).unwrap();
    let mut decoder = Decoder::from_adts(&first).unwrap();
    let rate = SAMPLE_RATES
        .iter()
        .position(|&r| r == first.sample_rate)
        .unwrap();
    let (mut setup, mut reader, mut frames, mut headers) = (None, Reader::new(), 0, 0);
    let mut at = 0;
    while at < data.len() {
        let h = parse_adts(&data[at..]).unwrap();
        let frame = &data[at + h.header_size..at + h.frame_length];
        decoder.read_frame(&mut Bits::new(frame)).unwrap();
        for fill in decoder.sbr_data() {
            let bytes = &fill.bytes[..fill.len];
            let p = read_sbr(bytes, fill.pair, rate, &mut setup).unwrap();
            let (start, len) = parametric_stereo(bytes, &p).unwrap();
            let before = reader.clone();
            let f = reader.read(bytes, start, len).unwrap();
            assert!(len - f.bits < 8, "{} of {len} bits", f.bits);
            headers += usize::from(before.header != Some(f.header) || frames == 0);
            frames += 1;
        }
        at += h.frame_length;
    }
    assert_eq!(frames, 11);
    assert!(headers >= 1);
}
