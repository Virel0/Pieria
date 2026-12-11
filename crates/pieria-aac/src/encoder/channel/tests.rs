use super::*;
use crate::bits::Bits;
use crate::encoder::analysis::Analysed;
use crate::encoder::mdct::{LONG, Transform};
use crate::encoder::psycho::model;
use crate::encoder::quantize::Quantizer;
use crate::ics::{Channel, Rate};

/// Two tones, noise and a click, over a frame's span.
fn span() -> Vec<f32> {
    let mut x = 7u32;
    (0..2048)
        .map(|n| {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            let noise = (x >> 8) as f32 / (1u32 << 24) as f32 - 0.5;
            let t = n as f32;
            0.3 * (t * 0.05).sin()
                + 0.05 * (t * 0.9).sin()
                + 0.02 * noise
                + if n == 1300 { 0.7 } else { 0.0 }
        })
        .collect()
}

/// Codes `span` with window information `info` at 44.1 kHz and offset `offset`, writes it, and
/// reads it back with the decoder's channel reader.
fn round_trip(info: Info, offset: i32) {
    let m = model(4);
    let top = (m.long.ranges.len(), m.short.ranges.len());
    let a = Analysed::new(m, &mut Transform::default(), &span(), info, top, 1024);
    let q = Quantizer::new(a);
    let mut quantized = Quantized {
        values: [0; 1024],
        exponents: Vec::new(),
        most: Vec::new(),
    };
    q.at(offset, &mut quantized);
    let bands = &q.analysed.bands;
    let top = max_sfb(bands, &quantized);
    assert!(top > 0);
    let coded = code(info, bands, &quantized, top, &mut Work::default());
    let mut w = Writer::default();
    write(&mut w, &coded, bands, &quantized, true);
    assert_eq!(w.len() as u32, coded.bits + info_bits(&coded.info));
    let bytes = w.finish();
    let mut channel = Channel::default();
    let rate = Rate::new(4).unwrap();
    channel.read(&mut Bits::new(&bytes), &rate, None).unwrap();
    assert_eq!(channel.info, coded.info);
    let edges = coded.info.bands(&rate);
    let mut window = 0usize;
    for (b, (&book, &sf)) in bands
        .iter()
        .zip(coded.books.iter().zip(&coded.scale_factors))
    {
        let (g, k) = (usize::from(b.group), usize::from(b.band));
        if k >= top {
            continue;
        }
        assert_eq!(channel.books[g][k], book);
        if book != 0 {
            assert_eq!(channel.values[g][k], sf);
        }
        // The band's lines, window by window of its group, as the decoder lays them out.
        let first: usize = coded.info.groups[..g].iter().map(|&s| usize::from(s)).sum();
        let size = usize::from(coded.info.groups[g]);
        let (lo, hi) = (usize::from(edges[k]), usize::from(edges[k + 1]));
        let stride = if coded.info.short() { 128 } else { 0 };
        let mut at = b.start;
        for w in first..first + size {
            let from = w * stride + lo;
            assert_eq!(
                &channel.quantized[from..w * stride + hi],
                &quantized.values[at..at + hi - lo]
            );
            at += hi - lo;
        }
        window = window.max(first + size);
    }
    assert!(window >= 1);
}

#[test]
fn long_and_grouped_short_channels_read_back_as_coded() {
    let long = Info {
        sequence: LONG,
        shape: 0,
        max_sfb: 0,
        groups: [1, 0, 0, 0, 0, 0, 0, 0],
        group_count: 1,
    };
    let short = Info {
        sequence: SHORT,
        groups: [3, 1, 4, 0, 0, 0, 0, 0],
        group_count: 3,
        ..long
    };
    for offset in [-20, 0, 8] {
        round_trip(long, offset);
        round_trip(short, offset);
    }
}

#[test]
fn noise_bands_read_back_with_their_energies() {
    // White noise at a high offset: the bands from 4 kHz up go as noise, book 13, each carrying
    // its energy, the first 9 bits from the global gain and the rest as differences.
    let mut x = 5u32;
    let span: Vec<f32> = (0..2048)
        .map(|n| {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            0.3 * (n as f32 * 0.05).sin() + 0.2 * ((x >> 8) as f32 / (1u32 << 24) as f32 - 0.5)
        })
        .collect();
    let info = Info {
        sequence: LONG,
        shape: 0,
        max_sfb: 0,
        groups: [1, 0, 0, 0, 0, 0, 0, 0],
        group_count: 1,
    };
    let m = model(4);
    let top = (m.long.ranges.len(), m.short.ranges.len());
    let q = Quantizer::new(Analysed::new(
        m,
        &mut Transform::default(),
        &span,
        info,
        top,
        1024,
    ));
    let mut quantized = Quantized {
        values: [0; 1024],
        exponents: Vec::new(),
        most: Vec::new(),
    };
    let mut noise = Vec::new();
    q.at_with(40, &mut quantized, &mut noise, None);
    assert!(noise.iter().flatten().count() >= 3, "{noise:?}");
    let bands = &q.analysed.bands;
    let top = max_sfb_with(bands, &quantized, &noise);
    let coded = code_with(info, bands, &quantized, &noise, top, &mut Work::default());
    let mut w = Writer::default();
    write(&mut w, &coded, bands, &quantized, true);
    assert_eq!(w.len() as u32, coded.bits + info_bits(&coded.info));
    let bytes = w.finish();
    let mut channel = Channel::default();
    let rate = Rate::new(4).unwrap();
    channel.read(&mut Bits::new(&bytes), &rate, None).unwrap();
    for (b, n) in noise.iter().enumerate().take(top) {
        assert_eq!(channel.books[0][b] == 13, n.is_some(), "band {b}");
        if let Some(n) = n {
            assert_eq!(channel.values[0][b], *n, "band {b}");
        }
    }
}
