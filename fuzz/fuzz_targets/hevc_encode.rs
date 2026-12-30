//! Encodes any bytes as a few small pictures with `pieria-hevcenc`, at a size, bit depth,
//! quantiser, quality or bit rate, speed, frame rate and count of B pictures the first bytes choose, with key
//! pictures where they say, and decodes the stream with Pieria's own decoder: nothing panics, the decoder finds
//! nothing wrong, its frames are the encoder's reconstruction, pictures asked for as key ones
//! are, and coding the frames again on 2 to 5 threads, given with Cb and Cr in planes, gives the
//! same bytes. What the stream is to say of its pictures reads back. Each picture is its
//! bytes, or the one before moved and changed by some of them, so that motion is searched and
//! found.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_core::{Error, Limits, Threads};
use pieria_headers::hdr::sei_light;
use pieria_headers::hevc::parse_sequence;
use pieria_headers::nal::annex_b;
use pieria_hevc::Decoder;
use pieria_hevcenc::{
    Cap, Chroma, Coded, Described, Encoder, Frame, Mastering, Rate, Settings, Speed, encode,
};

/// What a stream says, from `bytes`: some of it nothing H.265 can say.
fn described(bytes: &[u8]) -> Described {
    let mut bytes = bytes.iter().rev().copied().chain(std::iter::repeat(0));
    let mut next = || bytes.next().unwrap_or(0);
    let parts = next();
    let mut pair = || [0; 2].map(|_| u16::from_be_bytes([next(), next()]));
    let content = pair();
    let mastering = Mastering {
        primaries: [0; 3].map(|_| pair()),
        white: pair(),
        luminance: [0; 2].map(|_| {
            let [high, low] = pair();
            u32::from(high) << 16 | u32::from(low)
        }),
    };
    Described {
        colour: (parts & 1 != 0).then(|| content.map(|v| v as u8)).map(|[a, b]| [a, b, parts >> 4]),
        full_range: parts & 2 != 0,
        siting: (parts & 4 != 0).then_some(parts >> 5),
        mastering: (parts & 8 != 0).then_some(mastering),
        content_light: (parts & 16 != 0).then_some(content),
    }
}

/// Whether the key picture `coded` says `described`.
fn says(coded: &Coded, described: &Described) -> bool {
    let units = annex_b(&coded.data);
    let kind = |unit: &[u8]| unit[0] >> 1;
    let sps = units.iter().find(|u| kind(u) == 33).unwrap();
    let vui = parse_sequence(sps, &Limits::default()).unwrap().vui.unwrap();
    let signal = vui.signal;
    let colour = signal.and_then(|s| s.colour_description);
    let light: Vec<_> =
        units.iter().filter(|u| kind(u) == 39).map(|u| sei_light(&u[2..])).collect();
    let display = light.iter().find_map(|l| l.mastering);
    let content = light.iter().find_map(|l| l.content);
    colour.map(|c| [c.0, c.1, c.2]) == described.colour
        && signal.is_some_and(|s| s.video_full_range) == described.full_range
        && vui.chroma_sample_loc == described.siting.map(|s| (s, s))
        && display.map(|d| (d.primaries, d.white, [d.max_luminance, d.min_luminance]))
            == described.mastering.map(|m| (m.primaries, m.white, m.luminance.map(u64::from)))
        && content.map(|c| [c.max_cll, c.max_fall]) == described.content_light
}

/// Gives `encoder` the picture of `y` and `uv`, samples of `bytes` bytes, with its chroma in planes.
fn push_planes(
    encoder: &mut Encoder<'_>,
    (y, uv): (&[u8], &[u8]),
    bytes: usize,
    key: bool,
) -> Result<(), Error> {
    let plane = |n: usize| uv.chunks(bytes).skip(n).step_by(2).flatten().copied();
    let packed: Vec<u8> = y.iter().copied().chain(plane(0)).chain(plane(1)).collect();
    encoder.push_packed(&packed, Chroma::Planes, key)
}

/// Every frame of `raw` coded on `threads` threads, key where `keys` has a bit, by an encoder told
/// `described` and `speed`, given in planes where there is more than one thread.
fn encoded(
    (settings, speed, described): (Settings, Speed, Described),
    threads: usize,
    keys: u8,
    raw: &[Vec<u8>],
) -> Result<Vec<Coded>, Error> {
    let bytes = if settings.bit_depth > 8 { 2 } else { 1 };
    let luma = (settings.width * settings.height) as usize * bytes;
    let mut coded = Vec::new();
    encode(settings, Threads::new(threads), &Limits::default(), |e| {
        e.describe(described)?;
        e.set_speed(speed)?;
        for (n, frame) in raw.iter().enumerate() {
            let (y, uv) = frame.split_at(luma);
            let key = keys >> (n % 8) & 1 == 1;
            match threads {
                1 => e.push(&Frame { y, uv }, key)?,
                _ => push_planes(e, (y, uv), bytes, key)?,
            }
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
    // A bit rate with bit 6 of `step` is a live stream's.
    let speed = match rate {
        Rate::Bits { .. } if step & 0x40 != 0 => Speed::Live,
        _ => Speed::Usual,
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
    // What can't be said is refused, and then the stream says nothing.
    let mut said = described(bytes);
    if encoded((settings, speed, said), 1, keys, &[]).is_err() {
        said = Described::default();
    }
    let coded = encoded((settings, speed, said), 1, keys, &raw).unwrap();
    assert!(coded.iter().filter(|c| c.key).all(|c| says(c, &said)));
    assert_eq!(coded.len(), raw.len());
    let asked = |n: u64| n == 0 || keys >> (n % 8) & 1 == 1;
    // But at a constant quantiser, new scenes start with key pictures too.
    let held = !matches!(rate, Rate::Quantiser(_));
    assert!(coded.iter().all(|c| c.key == asked(c.number) || (c.key && held)));
    let threads = 2 + usize::from(form >> 2 & 3);
    assert!(encoded((settings, speed, said), threads, keys, &raw).unwrap() == coded);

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
