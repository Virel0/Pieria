//! Reads any bytes as an AV1 stream the way the GPU decoder's front end does: split into temporal
//! units in the low overhead format (the whole input as one unit where it can't be split), each
//! handed to `pieria_gpu::decode::av1::Stream`. Nothing panics, and every step is one a driver
//! can be handed: each frame decodes into a slot below 9 with at most 7 references, each in a
//! distinct slot below 9 and none in the frame's own, every reference name among them, none for
//! an intra frame; its bitstream starts with a frame header OBU or frame OBU, stays within the
//! limits and holds each of its tiles, as many as its layout has, at most 64 across and down,
//! with the layout's arrays as long as Vulkan reads them; its size lies within the sequence's
//! largest; and a slot is read out only once something was decoded into it. A refusal stops
//! the stream, as it stops a decoder.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_core::Limits;
use pieria_gpu::decode::Step;
use pieria_gpu::decode::av1::{Av1Step, Job, REFERENCES, SLOTS, Stream};
use pieria_headers::av1::temporal_units;

fuzz_target!(|data: &[u8]| {
    let limits = Limits {
        max_allocation: 1 << 20,
        max_elements: 1 << 12,
        ..Limits::default()
    };
    let units = temporal_units(data, &limits).unwrap_or_else(|_| vec![data]);
    let mut stream = Stream::new(&limits);
    let mut decoded = [false; SLOTS as usize];
    for unit in units {
        let mut steps = Vec::new();
        if stream.push(unit, &mut steps).is_err() {
            break;
        }
        check(&steps, &mut decoded, &limits);
    }
});

fn check(steps: &[Av1Step], decoded: &mut [bool; SLOTS as usize], limits: &Limits) {
    for step in steps {
        match step {
            Step::Decode(job) => {
                check_job(job, limits);
                decoded[usize::from(job.slot)] = true;
            }
            Step::Conceal { .. } => panic!("AV1 has nothing to conceal"),
            Step::Output { slot, .. } => assert!(decoded[usize::from(*slot)]),
        }
    }
}

fn check_job(job: &Job, limits: &Limits) {
    let f = job.format;
    assert_eq!((f.slots, f.references), (SLOTS, REFERENCES));
    assert!(job.slot < SLOTS);
    assert!(job.references.len() <= usize::from(REFERENCES));
    for (i, r) in job.references.iter().enumerate() {
        assert!(r.slot < SLOTS && r.slot != job.slot);
        assert!(job.references[..i].iter().all(|o| o.slot != r.slot));
    }
    assert_eq!(job.names.is_none(), job.header.is_intra());
    for name in job.names.iter().flatten() {
        assert!(job.references.iter().any(|r| r.slot == *name));
    }
    let [x, y, width, height] = f.crop;
    assert!(x == 0 && y == 0 && width > 0 && height > 0);
    assert!(width <= f.coded_extent[0] && height <= f.coded_extent[1]);
    assert_eq!(job.setup.size, [width, height]);
    assert!(job.bitstream.len() as u64 <= limits.max_allocation);
    assert!(matches!((job.bitstream[0] >> 3) & 0x0F, 3 | 6));
    let t = &job.header.tile_info;
    let (cols, rows) = (usize::from(t.tile_cols), usize::from(t.tile_rows));
    assert!((1..=64).contains(&cols) && (1..=64).contains(&rows));
    assert_eq!(job.tiles.len(), cols * rows);
    assert_eq!(t.mi_col_starts.len(), cols + 1);
    assert_eq!(t.mi_row_starts.len(), rows + 1);
    assert_eq!(t.width_in_sbs_minus_1.len(), cols);
    assert_eq!(t.height_in_sbs_minus_1.len(), rows);
    for tile in &job.tiles {
        assert!(tile.offset > 0 && tile.size > 0);
        assert!((tile.offset as usize + tile.size as usize) <= job.bitstream.len());
    }
}
