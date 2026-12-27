//! Encodes any bytes as a few small pictures with `pieria-h264enc`, at a size, quantiser or bit
//! rate, frame rate and count of B pictures the first bytes choose, with key pictures where they
//! say, and decodes the stream with Pieria's own decoder: nothing panics, the decoder finds
//! nothing wrong, its frames are the encoder's reconstruction, pictures asked for as key ones are,
//! and coding the frames again on 2 to 5 threads gives the same bytes, copied in or handed over
//! in buffers of their own with Cb and Cr apart and shared by turns. Each picture is its bytes, or the one before moved
//! and changed by some of them, so that motion is searched and found.

#![no_main]

use std::sync::Arc;

use libfuzzer_sys::fuzz_target;
use pieria_core::{Error, Limits, Threads};
use pieria_h264::Decoder;
use pieria_h264enc::{Chroma, Coded, Frame, Rate, Settings, Shared, encode};
use pieria_headers::nal::annex_b;

/// Every frame of `raw` coded on `threads` threads, key where `keys` has a bit.
fn encoded(
    settings: Settings,
    threads: usize,
    keys: u8,
    raw: &[Vec<u8>],
) -> Result<Vec<Coded>, Error> {
    let luma = (settings.width * settings.height) as usize;
    let mut coded = Vec::new();
    encode(settings, Threads::new(threads), &Limits::default(), |e| {
        for (n, frame) in raw.iter().enumerate() {
            let (y, uv) = frame.split_at(luma);
            e.push(&Frame { y, uv }, keys >> (n % 8) & 1 == 1)?;
            coded.extend(std::iter::from_fn(|| e.take()));
        }
        e.finish()?;
        coded.extend(std::iter::from_fn(|| e.take()));
        Ok(())
    })?;
    Ok(coded)
}

/// The same with the pictures handed over in buffers of their own, Cb and Cr apart, and every other
/// one shared, its lines a sample further from each other.
fn handed_over(
    settings: Settings,
    threads: usize,
    keys: u8,
    raw: &[Vec<u8>],
) -> Result<Vec<Coded>, Error> {
    let luma = (settings.width * settings.height) as usize;
    let mut coded = Vec::new();
    encode(settings, Threads::new(threads), &Limits::default(), |e| {
        for (n, frame) in raw.iter().enumerate() {
            let (y, uv) = frame.split_at(luma);
            let of = |channel| uv.iter().skip(channel).step_by(2);
            let key = keys >> (n % 8) & 1 == 1;
            if n % 2 == 0 {
                let own = y.iter().chain(of(0)).chain(of(1)).copied().collect();
                e.push_owned(own, Chroma::Planes, key)?;
                continue;
            }
            let wide = settings.width as usize;
            let apart = |plane: Vec<u8>, wide: usize| {
                let lines = plane.chunks(wide).flat_map(|line| [line, &[n as u8]].concat());
                (lines.collect(), wide + 1)
            };
            let [u, v] = [0, 1].map(|n| apart(of(n).copied().collect(), wide / 2));
            e.push_shared(Arc::new(Elsewhere([apart(y.to_vec(), wide), u, v])), key)?;
        }
        e.finish()?;
        coded.extend(std::iter::from_fn(|| e.take()));
        Ok(())
    })?;
    Ok(coded)
}

/// Planes, and how far their lines are from each other.
#[derive(Debug)]
struct Elsewhere([(Vec<u8>, usize); 3]);

impl Shared for Elsewhere {
    fn plane(&self, plane: usize) -> (&[u8], usize) {
        let plane = self.0.get(plane);
        plane.map_or((&[], 0), |(samples, stride)| (samples, *stride))
    }
}

fuzz_target!(|data: &[u8]| {
    let Some((&[a, b, qp, keys, form, step], bytes)) = data.split_first_chunk::<6>() else {
        return;
    };
    // From 52 on, a bit rate, as a buffer of one to eight pictures of its bits.
    let (num, den) = (1 + u32::from(keys) * 1000, 1001);
    let rate = match qp {
        0..52 => Rate::Quantiser(qp),
        _ => {
            let each = 20 * u64::from(qp - 51).pow(2);
            let target = (each * u64::from(num) / u64::from(den)).max(1);
            let most = target * (1 + u64::from(step & 1));
            let buffer = (1 + u64::from(step >> 1 & 7)) * (most * u64::from(den) / u64::from(num) + 1);
            Rate::Bits { target, most, buffer }
        }
    };
    let settings = Settings {
        width: 2 + 2 * u32::from(a % 50),
        height: 2 + 2 * u32::from(b % 50),
        frame_rate: (num, den),
        rate,
        between: form >> 5 & 3,
        reconstruction: true,
        sample_aspect_ratio: None,
    };
    // Bits 0-1 of `form`: 1 to 4 frames, or if bit 7 is set 4 to 16; bits 2-3: threads less 2;
    // bit 4: frames that move on from the one before, by `step` bytes; bits 5-6: B pictures in a
    // row.
    let (width, height) = (settings.width as usize, settings.height as usize);
    let size = width * height * 3 / 2;
    let mut source = bytes.iter().copied().cycle();
    let mut raw: Vec<Vec<u8>> = Vec::new();
    let count = (1 + usize::from(form & 3)) * if form & 0x80 != 0 { 4 } else { 1 };
    for n in 0..count {
        let frame = match raw.last() {
            Some(before) if form & 0x10 != 0 => {
                let from = before.iter().cycle().skip(usize::from(step) + n);
                let mut frame: Vec<u8> = from.take(size).copied().collect();
                for s in frame.iter_mut().skip(n).step_by(97) {
                    *s = source.next().unwrap_or(128);
                }
                frame
            }
            _ => (0..size).map(|_| source.next().unwrap_or(128)).collect(),
        };
        raw.push(frame);
    }
    let coded = encoded(settings, 1, keys, &raw).unwrap();
    assert_eq!(coded.len(), raw.len());
    let asked = |n: u64| n == 0 || keys >> (n % 8) & 1 == 1;
    assert!(coded.iter().all(|c| c.key || !asked(c.number)));
    let threads = 2 + usize::from(form >> 2 & 3);
    assert!(encoded(settings, threads, keys, &raw).unwrap() == coded);
    assert!(handed_over(settings, threads, keys, &raw).unwrap() == coded);

    let mut decoder = Decoder::new(&Limits::default());
    let mut shown: Vec<&Coded> = coded.iter().collect();
    shown.sort_by_key(|c| c.number);
    let mut reconstructions = shown.iter().map(|c| c.reconstruction.as_deref());
    let mut sink = |f: &pieria_h264::Frame<'_>| {
        assert!(reconstructions.next() == Some(Some(f.data)));
        Ok(())
    };
    for nal in coded.iter().flat_map(|c| annex_b(&c.data)) {
        decoder.push(nal, &mut sink).unwrap();
    }
    decoder.finish(&mut sink).unwrap();
    let stats = decoder.stats();
    assert_eq!((stats.damaged_slices, stats.concealed_macroblocks), (0, 0));
    assert!(reconstructions.next().is_none());
});
