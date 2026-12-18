//! VC-1 Advanced profile streams built field by field, as SMPTE ST 421:2013's tables lay their
//! headers out, and what the decoders' front end makes of them, without a GPU.

use pieria_core::Limits;
use pieria_gpu::decode::Step;
use pieria_gpu::decode::vc1::Stream;
use pieria_headers::nal::emulation_prevented;

use crate::gpu_decode::container::Presented;

/// A frame's picture type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    I,
    P,
    B,
}

/// Packs (value, width) fields most significant bit first, padding the last byte with zeros.
fn pack(fields: &[(u64, u32)]) -> Vec<u8> {
    let mut out = Vec::new();
    let bits = fields
        .iter()
        .flat_map(|&(value, width)| (0..width).rev().map(move |b| (value >> b) & 1 == 1));
    for (i, bit) in bits.enumerate() {
        if i % 8 == 0 {
            out.push(0);
        }
        *out.last_mut().unwrap() |= u8::from(bit) << (7 - i % 8);
    }
    out
}

/// A unit as the decoder takes it: its suffix, then `fields` and `tail` emulation prevented.
fn unit(suffix: u8, fields: &[(u64, u32)], tail: &[u8]) -> Vec<u8> {
    let mut payload = pack(fields);
    payload.extend_from_slice(tail);
    let mut out = vec![suffix];
    out.extend(emulation_prevented(&payload));
    out
}

/// A progressive 64x32 sequence header and an entry point with every tool off: the units
/// before the first frame.
pub(super) fn config() -> Vec<Vec<u8>> {
    // PROFILE, LEVEL, COLORDIFF_FORMAT, post-processing, POSTPROCFLAG, the size, PULLDOWN,
    // INTERLACE, TFCNTRFLAG, FINTERPFLAG, a reserved 1, PSF, DISPLAY_EXT, HRD_PARAM_FLAG.
    let sequence = [
        (3, 2),
        (2, 3),
        (1, 2),
        (0, 8),
        (0, 1),
        (31, 12),
        (15, 12),
        (0, 4),
        (1, 1),
        (0, 3),
    ];
    // BROKEN_LINK, CLOSED_ENTRY, nine bits of tools, QUANTIZER, CODED_SIZE_FLAG, and no range
    // mapping.
    let entry = [(0, 1), (1, 1), (0, 9), (0, 2), (0, 1), (0, 1), (0, 1)];
    vec![unit(0x0F, &sequence, &[0x80]), unit(0x0E, &entry, &[0x80])]
}

/// A raw bitplane.
const RAW: [(u64, u32); 2] = [(0, 1), (0, 4)];

/// A progressive frame of `kind`, as one unit.
pub(super) fn frame(kind: Kind) -> Vec<u8> {
    let mut f: Vec<(u64, u32)> = match kind {
        Kind::I => vec![(6, 3), (0, 1), (9, 5)],
        Kind::P => vec![(0, 1), (0, 1), (9, 5), (1, 1)],
        Kind::B => vec![(2, 2), (0, 1), (0, 3), (9, 5), (1, 1)],
    };
    match kind {
        Kind::I => f.extend(RAW.iter().chain(&[(0, 1), (0, 1), (0, 1)])),
        Kind::P => f.extend(RAW.iter().chain(&[(0, 2), (0, 2), (0, 1), (0, 1)])),
        Kind::B => f.extend(RAW.iter().chain(&RAW).chain(&[(0, 4), (0, 1), (0, 1)])),
    }
    unit(0x0D, &f, &[0x12, 0, 0, 1, 0x80])
}

/// A stream in decoding order: groups of an I picture, then twice a P picture and the two B
/// pictures shown before it; the two B pictures stored after each I picture are shown before
/// it and predicted from the anchor before, so a group can't be decoded from its I picture
/// alone. Each frame's kind, and the numbers of the frames with I pictures.
pub(super) fn groups(count: usize) -> (Vec<Kind>, Vec<usize>) {
    let (mut kinds, mut keys) = (Vec::new(), Vec::new());
    for group in 0..count {
        keys.push(kinds.len());
        kinds.push(Kind::I);
        if group > 0 {
            kinds.extend([Kind::B, Kind::B]);
        }
        kinds.extend([Kind::P, Kind::B, Kind::B, Kind::P, Kind::B, Kind::B]);
    }
    (kinds, keys)
}

/// The timestamps a file gives `kinds`' frames, 40 ms apart from 0: decoding times, in the
/// order stored (`decoding`), or presentation times, each anchor after the B pictures stored
/// behind it, a frame later than its decoding time.
pub(super) fn timestamps(kinds: &[Kind], decoding: bool) -> Vec<i64> {
    if decoding {
        return (0..kinds.len() as i64).map(|n| n * 40).collect();
    }
    // A B picture is shown when it is decoded; an anchor when the next anchor is.
    let mut times = vec![0; kinds.len()];
    let mut waiting = None;
    for (n, kind) in kinds.iter().enumerate() {
        if *kind == Kind::B {
            times[n] = n as i64 * 40;
        } else if let Some(anchor) = waiting.replace(n) {
            times[anchor] = n as i64 * 40;
        }
    }
    if let Some(anchor) = waiting {
        times[anchor] = kinds.len() as i64 * 40;
    }
    times
}

/// The time of each picture a run puts out, reading `kinds` and `stamps` from frame `from`
/// on, as `transcode` times VC-1 through NVDEC: the front end tags pictures by place, and
/// each takes its place's time, a frame on where the timestamps are decoding times
/// (`delayed`).
pub(super) fn shown(kinds: &[Kind], stamps: &[i64], from: usize, delayed: bool) -> Vec<i64> {
    let limits = Limits::default();
    let mut front = Stream::new(&limits);
    front.tag_by_place();
    let mut presented = Presented::new((1, 1_000));
    presented.by_place(delayed);
    let mut steps = Vec::new();
    for unit in config() {
        front.push(&unit, &mut steps).unwrap();
    }
    let mut times = Vec::new();
    let mut take = |steps: &mut Vec<_>, presented: &Presented| {
        for step in steps.drain(..) {
            if let Step::Output { tag, .. } = step {
                times.push(presented.pts(tag.unwrap()).unwrap());
            }
        }
    };
    for (kind, &stamp) in kinds.iter().zip(stamps).skip(from) {
        front.set_tag(Some(presented.read(stamp)));
        front.push(&frame(*kind), &mut steps).unwrap();
        take(&mut steps, &presented);
    }
    front.finish(&mut steps).unwrap();
    take(&mut steps, &presented);
    times
}
