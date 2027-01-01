//! Encodes any bytes as a short sequence of small pictures with `pieria-av1enc` coding its
//! pictures in groups, the last of a group first and the rest between two others, at a size,
//! bit depth, quantizer, group size, key frame interval, tiling and rate control the first
//! bytes choose, and decodes every temporal unit with `pieria-av1dec`: nothing panics, there
//! is one unit for each picture, each shows one frame, and that frame is the encoder's
//! reconstruction, sample for sample. If a bit asks, the pictures are coded again on 3
//! threads, which must give the same units. The two crates were written apart from the same
//! specification, so each checks the other over frames hidden and shown later, blocks
//! predicted from two frames and blocks in skip mode.

#![no_main]

use std::sync::Arc;

use libfuzzer_sys::fuzz_target;
use pieria_av1dec::{Decoder, Frame};
use pieria_av1enc::{Encoded, Gop, Picture, Preset, Rate, Settings, Shared, Tiling, Tools};
use pieria_core::{Limits, Threads};

/// A picture of 8 bits read where it lies, its rows further apart than they are long.
#[derive(Debug)]
struct Held([(Vec<u8>, usize); 3]);

impl Held {
    fn of(picture: &Picture<'_>, width: usize) -> Self {
        let plane = |samples: &[u16], w: usize| {
            let rows = samples.chunks(w).map(|row| row.iter().map(|&s| s as u8).chain([7; 5]));
            (rows.flatten().collect(), w + 5)
        };
        let half = width.div_ceil(2);
        Self([plane(picture.y, width), plane(picture.u, half), plane(picture.v, half)])
    }
}

impl Shared for Held {
    fn plane(&self, plane: usize) -> (&[u8], usize) {
        (&self.0[plane].0, self.0[plane].1)
    }
}

/// The frames a decoder shows of `units`, as planes of 16-bit samples.
fn decode(units: &[Encoded]) -> Vec<[Vec<u16>; 3]> {
    let mut decoder = Decoder::new(&Limits::default());
    let mut frames = Vec::new();
    let mut sink = |f: &Frame<'_>| {
        let (w, h) = (f.size[0] as usize, f.size[1] as usize);
        let wide = f.bit_depth > 8;
        let all: Vec<u16> = if wide {
            let pairs = f.data.as_chunks::<2>().0.iter();
            pairs.map(|&s| u16::from_le_bytes(s) >> (16 - f.bit_depth)).collect()
        } else {
            f.data.iter().map(|&s| u16::from(s)).collect()
        };
        let (luma, chroma) = all.split_at(w * h);
        let u = chroma.iter().step_by(2).copied().collect();
        let v = chroma.iter().skip(1).step_by(2).copied().collect();
        frames.push([luma.to_vec(), u, v]);
        Ok(())
    };
    for unit in units {
        decoder.push(&unit.data, &mut sink).unwrap();
    }
    decoder.finish(&mut sink).unwrap();
    assert_eq!((decoder.units_dropped(), decoder.frames_skipped()), (0, 0));
    frames
}

fuzz_target!(|data: &[u8]| {
    let Some((&[a, b, c, d, e, t], samples)) = data.split_first_chunk::<6>() else {
        return;
    };
    // Sides of 8 to 135: a group needs room for a vector to point somewhere.
    let settings = Settings {
        width: 8 + u32::from(a & 0x7f),
        height: 8 + u32::from(b & 0x7f),
        bit_depth: if c & 1 == 1 { 10 } else { 8 },
        quantizer: 1 + d % 255,
    };
    // Bits 0-3 of `e`: 2 to 17 pictures; bits 3-4: the deblocking filter and CDEF; bits
    // 5-6: a key frame every 3, 6, 11 or 20; bit 7: a target bit rate. Bits 0-1 of `t`:
    // groups of up to 1, 2, 4 or 8; bit 4: CDFs carried; bit 5: two tile columns; bit 6: a
    // key frame asked for part way.
    let frames = 2 + usize::from(e & 15);
    let key_interval = [3, 6, 11, 20][usize::from((e >> 5) & 3)];
    let tools = Tools {
        deblock: e & 0x08 != 0,
        cdef: e & 0x10 != 0,
        restoration: false,
    };
    let tiling = Tiling {
        carry_cdfs: t & 0x10 != 0,
        ..Tiling::uniform((t >> 5) & 1, 0)
    };
    let rate = match e & 0x80 != 0 {
        true => Rate::TargetBitrate {
            bits_per_second: 1000 * (1 + u64::from(d)),
            frame_rate: (25, 1),
        },
        false => Rate::ConstantQuality,
    };
    let open = |threads: usize| {
        Gop::tiled(settings, key_interval, &tiling, &Limits::default())
            .unwrap()
            .with_tools(tools)
            .with_preset(Preset::LIVE)
            .with_threads(Threads::new(threads))
            .with_rate(rate)
            .unwrap()
            .with_between(1 << (t & 3))
            .with_reconstruction()
    };
    let mut gop = open(1);
    // Bit 1 of `c`: the same pictures coded again on 3 threads.
    let mut threaded = (c & 2 != 0).then(|| open(3));
    let (w, h) = (settings.width as usize, settings.height as usize);
    let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
    let max = (1u16 << settings.bit_depth) - 1;
    // The bytes, repeated as needed and smoothed, moved by as much from each picture to
    // the next (bits 2-4 of `c` say how much), so that a picture is predicted as well from
    // one several before it and groups form; a flat grey without any.
    let step = |width: usize| 1 + usize::from((c >> 2) & 3) + width * usize::from((c >> 4) & 1);
    let plane = |n: usize, width: usize, frame: usize| -> Vec<u16> {
        let at = |i: usize| samples.get(i % samples.len().max(1)).copied();
        (0..n)
            .map(|i| {
                let i = i + frame * step(width);
                let sum: Option<u16> = [i, i + 1, i + width, i + width + 1]
                    .into_iter()
                    .map(|i| at(i).map(u16::from))
                    .sum();
                match sum {
                    Some(sum) if settings.bit_depth > 8 => sum & max,
                    Some(sum) => sum / 4,
                    None => 1 << (settings.bit_depth - 1),
                }
            })
            .collect()
    };
    let (mut units, mut again) = (Vec::new(), Vec::new());
    for n in 0..frames {
        let y = plane(w * h, w, n);
        let (u, v) = (plane(cw * ch, cw, n), plane(cw * ch, cw, n + 1));
        let picture = Picture {
            y: &y,
            u: &u,
            v: &v,
        };
        let asked = t & 0x40 != 0 && n == frames / 2;
        let both = [(Some(&mut gop), &mut units, false), (threaded.as_mut(), &mut again, true)];
        for (gop, out, lent) in both {
            let Some(gop) = gop else { continue };
            if asked {
                gop.start_group();
            }
            // The second time, pictures of 8 bits are read where they lie.
            let units = match lent && settings.bit_depth == 8 {
                true => gop.push_shared(Arc::new(Held::of(&picture, w))),
                false => gop.push(&picture),
            };
            out.extend(units.unwrap());
        }
    }
    units.extend(gop.flush().unwrap());
    assert_eq!(units.len(), frames);
    if let Some(threaded) = threaded.as_mut() {
        again.extend(threaded.flush().unwrap());
        assert!(units == again, "3 threads code other units than 1");
    }
    let shown = decode(&units);
    assert_eq!(shown.len(), frames);
    for (n, (frame, unit)) in shown.iter().zip(&units).enumerate() {
        assert!(*frame == unit.reconstruction, "frame {n} is not the encoder's");
    }
});
