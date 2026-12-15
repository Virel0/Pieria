//! Reads any bytes as VC-1 the way the GPU decoders do. The first byte picks how: an Advanced
//! profile byte stream split at its start codes; or a Simple or Main profile stream, annex L's
//! sequence layer built from the next four bytes as `STRUCT_C` and a size, then frames of the
//! lengths their first byte gives. `pieria_gpu`'s VC-1 front end turns the units into steps, and
//! every picture's VA-API buffers and NVDEC layout are built. Nothing panics; each picture
//! decodes into a slot below 3 that neither of its references is in; each slot put out was
//! decoded into; the buffers always build, naming the picture's own references, a bitplane of
//! one nibble a macroblock, and slices inside its data. The picture and slice header readers
//! are also given the bytes as they are under a coding made from the first bytes. A refusal
//! stops the stream, as it stops a decoder.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_core::Limits;
use pieria_gpu::decode::Step;
use pieria_gpu::decode::vc1::{SLOTS, Stream, Vc1Step};
use pieria_headers::nal::annex_b;
use pieria_headers::vc1::{self, Coding, Profile};

const SURFACES: [u32; 3] = [10, 11, 12];

fuzz_target!(|data: &[u8]| {
    let limits = Limits {
        max_allocation: 1 << 20,
        max_elements: 1 << 12,
        ..Limits::default()
    };
    let Some((&mode, rest)) = data.split_first() else {
        return;
    };
    headers(rest, &limits);
    let units: Vec<Vec<u8>> = if mode & 1 == 0 {
        annex_b(rest).into_iter().map(<[u8]>::to_vec).collect()
    } else {
        simple_main(rest)
    };
    let mut stream = Stream::new(&limits);
    let mut decoded = [false; SLOTS as usize];
    for unit in &units {
        let mut steps = Vec::new();
        if stream.push(unit, &mut steps).is_err() {
            return;
        }
        check(&steps, &mut decoded);
    }
    let mut steps = Vec::new();
    if stream.finish(&mut steps).is_ok() {
        check(&steps, &mut decoded);
    }
});

/// Annex L's sequence layer of `STRUCT_C` `data[0..4]`, the size from `data[4..6]`, then frames
/// whose first byte is their length.
fn simple_main(data: &[u8]) -> Vec<Vec<u8>> {
    let (Some(c), Some(size)) = (data.get(..4), data.get(4..6)) else {
        return Vec::new();
    };
    let (width, height) = (u32::from(size[0]) * 4 + 2, u32::from(size[1]) * 4 + 2);
    let mut layer = vec![0xFF, 0xFF, 0xFF, 0xC5, 4, 0, 0, 0];
    layer.extend(c);
    for word in [height, width, 12, 0, 0, u32::MAX] {
        layer.extend(word.to_le_bytes());
    }
    let mut units = vec![layer];
    let mut rest = &data[6..];
    while let Some((&len, tail)) = rest.split_first() {
        let (frame, after) = tail.split_at(usize::from(len).min(tail.len()));
        units.push(frame.to_vec());
        rest = after;
    }
    units
}

/// The picture and slice header readers on `data` under a coding its first bytes make.
fn headers(data: &[u8], limits: &Limits) {
    let flag = |i: usize, bit: u8| data.get(i).is_some_and(|b| b & (1 << bit) != 0);
    let byte = |i: usize| data.get(i).copied().unwrap_or(0);
    let profile = match byte(0) % 3 {
        0 => Profile::Simple,
        1 => Profile::Main,
        _ => Profile::Advanced,
    };
    let coding = Coding {
        profile,
        size: (u32::from(byte(1)) * 8 + 2, u32::from(byte(2)) * 8 + 2),
        interlace: flag(3, 0),
        pulldown: flag(3, 1),
        psf: flag(3, 2),
        frame_counter: flag(3, 3),
        postproc_flag: flag(3, 4),
        frame_interpolation: flag(3, 5),
        multires: flag(3, 6),
        range_reduction: flag(3, 7),
        max_b_frames: byte(4) & 7,
        panscan: flag(4, 3),
        refdist: flag(4, 4),
        loop_filter: flag(4, 5),
        extended_mv: flag(4, 6),
        extended_dmv: flag(4, 7),
        dquant: byte(5) & 3,
        vstransform: flag(5, 2),
        overlap: flag(5, 3),
        quantizer: (byte(5) >> 4) & 3,
        ..Coding::default()
    };
    let body = data.get(6..).unwrap_or_default();
    let (cols, rows) = coding.macroblocks();
    let planes = (cols * rows) as usize;
    if let Ok(h) = vc1::parse_picture(body, &coding, limits) {
        assert!(h.header_bits <= body.len() as u64 * 8);
        for plane in [&h.planes.acpred, &h.planes.skipmb, &h.planes.directmb] {
            if let Some(vc1::Plane::Bits(b)) = plane {
                assert_eq!(b.len(), planes);
                assert!(b.iter().all(|&v| v <= 1));
            }
        }
        assert!(h.pquant <= 31 && h.bfraction <= 22 && h.bfraction != 21 && h.mvrange <= 3);
    }
    let after = u16::from(body.first().copied().unwrap_or(0) % 4);
    if let Ok(s) = vc1::parse_slice(body, &coding, after, limits) {
        assert!(s.address > after && u32::from(s.address) < rows);
        assert!(s.header_bits <= body.len() as u64 * 8);
    }
}

fn check(steps: &[Vc1Step], decoded: &mut [bool; SLOTS as usize]) {
    for step in steps {
        match step {
            Step::Decode(job) => {
                assert!(job.slot < SLOTS);
                for r in [job.forward, job.backward].into_iter().flatten() {
                    assert!(r < SLOTS && r != job.slot);
                }
                let named = pieria_vaapi::fuzzing::vc1(job, &SURFACES).unwrap();
                let surface = |s: Option<u8>| s.map_or(u32::MAX, |s| SURFACES[usize::from(s)]);
                assert_eq!(named.references, [surface(job.forward), surface(job.backward)]);
                let (cols, rows) = job.coding.macroblocks();
                if let Some(len) = named.bitplanes {
                    assert_eq!(len, ((cols * rows) as usize).div_ceil(2));
                }
                assert!(!named.slices.is_empty());
                for &(offset, size, bits) in &named.slices {
                    assert!(size > 0 && (offset + size) as usize <= job.bitstream.len());
                    assert!(u64::from(bits) <= u64::from(size) * 8);
                }
                pieria_nvenc::nvdec::check_vc1(job).unwrap();
                decoded[usize::from(job.slot)] = true;
            }
            Step::Conceal { .. } => panic!("VC-1 conceals nothing"),
            Step::Output { slot, .. } => assert!(decoded[usize::from(*slot)]),
        }
    }
}
