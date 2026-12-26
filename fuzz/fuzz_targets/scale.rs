//! Scales any bytes as a picture with `pieria-scale`, at sizes, a depth, a range, chroma places
//! and a filter the first bytes choose, some of them refused: nothing panics, a picture comes out
//! whole, and the vector code gives its twins' bytes.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_core::Limits;
use pieria_scale::{Filter, Settings, twins};

fuzz_target!(|data: &[u8]| {
    let Some((&[w, h, to_w, to_h, form, sited], bytes)) = data.split_first_chunk::<6>() else {
        return;
    };
    let output = [to_w, to_h].map(u32::from);
    // Widths up to 1,020, and as often one near the output's.
    let wide = u32::from(w) * if form & 1 == 0 { 1 } else { 4 };
    let place = |at: u8| f32::from(sited >> at & 3) / if form & 32 == 0 { 3.0 } else { 2.0 };
    let settings = Settings {
        input: [wide, u32::from(h)],
        output,
        depth: if form & 2 == 0 { 8 } else { 10 },
        full_range: form & 4 != 0,
        siting: [[place(0), place(2)], [place(4), place(6)]],
        filter: if form & 8 == 0 {
            Filter::Bicubic
        } else {
            Filter::Bilinear
        },
    };
    let Ok(scalers) = twins::scalers(&settings, &Limits::default()) else {
        return;
    };
    let chroma = |[w, h]: [u32; 2]| 2 * w.div_ceil(2) * h.div_ceil(2);
    let samples = |size: [u32; 2]| (size[0] * size[1] + chroma(size)) as usize;
    let given = samples(settings.input) * if settings.depth > 8 { 2 } else { 1 };
    // The bytes over and over, turned a little each time, or the extremes they choose between.
    let picture: Vec<u8> = (0..given)
        .map(|i| {
            let byte = bytes.get(i % bytes.len().max(1)).copied().unwrap_or(0);
            match form & 16 {
                0 => byte.wrapping_add((i / bytes.len().max(1)) as u8),
                _ => (byte >> (i % 7) & 1) * 255,
            }
        })
        .collect();
    let mut first: Option<Vec<u8>> = None;
    for mut scaler in scalers {
        let mut out = Vec::new();
        assert!(scaler.picture(&picture, &mut out).is_ok());
        assert_eq!(out.len(), samples(output));
        match &first {
            Some(first) => assert!(*first == out, "{settings:?}"),
            None => first = Some(out),
        }
    }
});
