//! Encodes any bytes as a few small pictures with `pieria-hevcenc`, at a size, bit depth,
//! quantiser, quality or bit rate, frame rate and count of B pictures the first bytes choose, with key
//! pictures where they say, and decodes the stream with Pieria's own decoder: nothing panics, the decoder finds
//! nothing wrong, its frames are the encoder's reconstruction, pictures asked for as key ones
//! are, and coding the frames again on 2 to 5 threads gives the same bytes. Each picture is its
//! bytes, or the one before moved and changed by some of them, so that motion is searched and
//! found.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_core::{Error, Limits, Threads};
use pieria_headers::nal::annex_b;
use pieria_hevc::Decoder;
use pieria_hevcenc::{Cap, Coded, Frame, Rate, Settings, encode};

/// Every frame of `raw` coded on `threads` threads, key where `keys` has a bit.
fn encoded(
    settings: Settings,
    threads: usize,
    keys: u8,
    raw: &[Vec<u8>],
) -> Result<Vec<Coded>, Error> {
    let bytes = if settings.bit_depth > 8 { 2 } else { 1 };
    let luma = (settings.width * settings.height) as usize * bytes;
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

fuzz_target!(|data: &[u8]| {
    let Some((&[a, b, qp, keys, form, step], bytes)) = data.split_first_chunk::<6>() else {
        return;
    };
    // The top bit of `qp`: ten bits a sample.
    let ten = qp & 0x80 != 0;
    // The other seven bits: a quantiser, or from 52 on a bit rate, with a cap of up to twice
    // it and a buffer of one to eight pictures of that. With bit 7 of `step`, a quantiser is a
    // quality, and a bit rate is the cap of one that bits 4 to 6 choose.
    let (num, den) = (1 + u32::from(keys) * 1000, 1001);
    let rate = match qp & 0x7F {
        quality @ 0..52 if step & 0x80 != 0 => Rate::Quality { quality, cap: None },
        qp @ 0..52 => Rate::Quantiser(qp),
        high => {
            let each = 20 * u64::from(high - 51).pow(2);
            let target = (each * u64::from(num) / u64::from(den)).max(1);
            let most = target * (1 + u64::from(step & 1));
            let pictures = 1 + u64::from(step >> 1 & 7);
            let buffer = pictures * (most * u64::from(den) / u64::from(num) + 1);
            if step & 0x80 != 0 {
                let cap = Some(Cap { most, buffer });
                Rate::Quality { quality: (step >> 4 & 7) * 7, cap }
            } else {
                Rate::Bits { target, most, buffer }
            }
        }
    };
    let settings = Settings {
        width: 16 + 2 * u32::from(a % 60),
        height: 16 + 2 * u32::from(b % 60),
        bit_depth: if ten { 10 } else { 8 },
        frame_rate: (num, den),
        rate,
        between: form >> 5 & 3,
        reconstruction: true,
        sample_aspect_ratio: (step & 1 == 1).then_some([u16::from(a) + 1, u16::from(b) + 1]),
    };
    // Bits 0-1 of `form`: 1 to 4 frames, or if bit 7 is set 3 to 12; bits 2-3: threads less 2;
    // bit 4: frames that move on from the one before, by `step` samples; bits 5-6: B pictures
    // in a row.
    let (width, height) = (settings.width as usize, settings.height as usize);
    let size = width * height * 3 / 2;
    let mut source = bytes.iter().copied().cycle();
    let mut frames: Vec<Vec<u8>> = Vec::new();
    let count = (1 + usize::from(form & 3)) * if form & 0x80 != 0 { 3 } else { 1 };
    for n in 0..count {
        let frame = match frames.last() {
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
        frames.push(frame);
    }
    // At ten bits each byte is a sample's high bits, and its low two bits come again below.
    let wide = |frame: &Vec<u8>| -> Vec<u8> {
        let sample = |&s: &u8| ((u16::from(s) << 2 | u16::from(s & 3)) << 6).to_le_bytes();
        frame.iter().flat_map(sample).collect()
    };
    let raw: Vec<Vec<u8>> = if ten { frames.iter().map(wide).collect() } else { frames };
    let coded = encoded(settings, 1, keys, &raw).unwrap();
    assert_eq!(coded.len(), raw.len());
    let asked = |n: u64| n == 0 || keys >> (n % 8) & 1 == 1;
    // But at a constant quantiser, new scenes start with key pictures too.
    let held = !matches!(rate, Rate::Quantiser(_));
    assert!(coded.iter().all(|c| c.key == asked(c.number) || (c.key && held)));
    let threads = 2 + usize::from(form >> 2 & 3);
    assert!(encoded(settings, threads, keys, &raw).unwrap() == coded);

    let mut decoder = Decoder::new(&Limits::default());
    let mut shown: Vec<&Coded> = coded.iter().collect();
    shown.sort_by_key(|c| c.number);
    let mut reconstructions = shown.iter().map(|c| c.reconstruction.as_deref());
    let mut sink = |f: &pieria_hevc::Frame<'_>| {
        assert!(f.size == [settings.width, settings.height]);
        assert!(reconstructions.next() == Some(Some(f.data)));
        Ok(())
    };
    for nal in coded.iter().flat_map(|c| annex_b(&c.data)) {
        decoder.push(nal, &mut sink).unwrap();
    }
    decoder.finish(&mut sink).unwrap();
    let stats = decoder.stats();
    assert_eq!(
        (stats.damaged_slices, stats.concealed_blocks, stats.missing_references),
        (0, 0, 0)
    );
    assert!(reconstructions.next().is_none());
});
