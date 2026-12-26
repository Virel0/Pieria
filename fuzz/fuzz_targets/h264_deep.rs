//! Decodes any bytes as an H.264 stream on the processor (`pieria_h264::Decoder`), as `h264_cpu`
//! does, whatever its bit depth, twice: semi-planar on one thread and as planes on three.
//! Nothing panics or hangs; every frame holds exactly a picture of its size and bit depth; and
//! the two give the same frames, sample for sample, the same stats and the same refusal. A
//! sample above 8 bits is at the top of its two bytes in the one and at the bottom in the other,
//! with nothing in the bits it doesn't take.

#![no_main]

use libfuzzer_sys::fuzz_target;

use pieria_core::{Limits, Threads};
use pieria_h264::{Frame, Stats, decode_threaded};
use pieria_headers::nal::annex_b;

/// A frame's size, its bit depth, and its samples, Y then Cb then Cr, as numbers.
type Picture = ([u32; 2], u8, Vec<u16>);

/// The samples of `f`, semi-planar or `planar`, as numbers in planes.
fn picture(f: &Frame<'_>, planar: bool) -> Picture {
    let (w, h) = (f.size[0] as usize, f.size[1] as usize);
    assert!(w > 0 && h > 0 && w * h <= 1 << 18);
    let (luma, chroma) = (w * h, w.div_ceil(2) * h.div_ceil(2));
    let samples: Vec<u16> = if f.bit_depth == 8 {
        f.data.iter().map(|&s| s.into()).collect()
    } else {
        assert!(matches!(f.bit_depth, 9 | 10));
        assert_eq!(f.data.len() % 2, 0);
        f.data.as_chunks::<2>().0.iter().map(|&s| u16::from_le_bytes(s)).collect()
    };
    assert_eq!(samples.len(), luma + 2 * chroma);
    let planes = if planar {
        samples
    } else {
        let down = if f.bit_depth == 8 { 0 } else { 16 - u32::from(f.bit_depth) };
        assert!(samples.iter().all(|s| (s >> down) << down == *s));
        let (y, uv) = samples.split_at(luma);
        let every_other = |from: usize| uv.iter().skip(from).step_by(2);
        y.iter()
            .chain(every_other(0))
            .chain(every_other(1))
            .map(|s| s >> down)
            .collect()
    };
    assert!(planes.iter().all(|&s| u32::from(s) < 1 << f.bit_depth));
    (f.size, f.bit_depth, planes)
}

/// What decoding `data` on `threads` threads gave: the frames, the stats, and whether the stream
/// was refused.
fn decode(data: &[u8], threads: usize, planar: bool) -> (Vec<Picture>, Stats, bool) {
    let limits = Limits {
        max_allocation: 1 << 18,
        max_elements: 1 << 14,
        ..Limits::default()
    };
    let run = decode_threaded(Threads::new(threads), limits, |d| {
        d.set_planar(planar);
        let mut frames = Vec::new();
        let mut sink = |f: &Frame<'_>| {
            frames.push(picture(f, planar));
            if planar {
                let mut written = Vec::new();
                f.write_planar(&mut written)?;
                assert_eq!(written, f.data, "written from where it is, a frame is its copy");
            }
            Ok(())
        };
        let refused = annex_b(data).iter().any(|nal| d.push(nal, &mut sink).is_err());
        if !refused {
            let _ = d.finish(&mut sink);
        }
        (frames, d.stats(), refused)
    });
    run.expect("the threads start and stop")
}

fuzz_target!(|data: &[u8]| {
    assert_eq!(decode(data, 1, false), decode(data, 3, true));
});
