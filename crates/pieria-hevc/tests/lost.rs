//! What stands for a reference picture that is lost.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use std::path::Path;

use pieria_bits::crc32_ieee;
use pieria_core::{Limits, Threads};
use pieria_headers::nal::annex_b;
use pieria_hevc::{Decoder, Frame, Stats, decode_threaded};

/// What NVDEC decodes `hevc-open-gop-176x144` without its second picture to, told to use the
/// nearest decoded reference in place of the lost one (`docs/decisions/gpu-hevc-decode.md`): the
/// CRC-32 of each picture as NV12, in output order.
const NVDEC: [u32; 23] = [
    0xbdf9_ea1d,
    0xd6ca_3e25,
    0x3aaa_ccd4,
    0xb969_f516,
    0xbd92_ddc4,
    0x3b58_c6e5,
    0xd226_0ef4,
    0x4abf_cdd4,
    0x0e4a_7124,
    0x5f34_413a,
    0x1d30_dd71,
    0x1cd9_899b,
    0x7da4_4a65,
    0x430a_04ce,
    0x86b5_5885,
    0x5d46_57ee,
    0x2d4a_7ed2,
    0x1972_8187,
    0x0388_d525,
    0x9ca6_5cc6,
    0xccaf_5424,
    0x5d62_1708,
    0xfe72_01da,
];

/// The NAL units of the Annex B stream `data` without those of its picture `lost`, counted in
/// coded order.
fn without(data: &[u8], lost: usize) -> Vec<&[u8]> {
    let mut begun = 0;
    annex_b(data)
        .into_iter()
        .filter(|nal| {
            let segment = nal[0] >> 1 < 32;
            begun += usize::from(segment && nal[2] & 0x80 != 0);
            !segment || begun != lost + 1
        })
        .collect()
}

/// The CRC-32 of each frame `units` decode to on `threads` threads, and the stats.
fn decode(units: &[&[u8]], threads: usize) -> (Vec<u32>, Stats) {
    decode_threaded(
        Threads::new(threads),
        Limits::default(),
        |d: &mut Decoder| {
            let mut crcs = Vec::new();
            let mut sink = |f: &Frame<'_>| {
                crcs.push(crc32_ieee(f.data));
                Ok(())
            };
            for nal in units {
                d.push(nal, &mut sink).unwrap();
            }
            d.finish(&mut sink).unwrap();
            (crcs, d.stats())
        },
    )
    .unwrap()
}

#[test]
fn the_nearest_reference_stands_for_a_lost_one_as_on_the_gpu() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../pieria-cli/tests/files/hevc-open-gop-176x144.h265");
    let data = std::fs::read(path).unwrap();
    let units = without(&data, 1);
    for threads in [1, 2, 8] {
        let (crcs, stats) = decode(&units, threads);
        assert_eq!(crcs, NVDEC, "{threads} threads");
        assert_eq!(stats.missing_references, 6, "{threads} threads");
    }
}
