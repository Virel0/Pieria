use std::path::PathBuf;

use pieria_core::Limits;
use pieria_gpu::decode::Step;
use pieria_gpu::decode::av1::{SLOTS, Stream};
use pieria_headers::av1::temporal_units;

use super::*;

/// Each frame to decode in one of the GPU crate's AV1 streams.
fn jobs(name: &str) -> Vec<Job> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../pieria-gpu/tests/files")
        .join(name);
    let data = std::fs::read(path).unwrap();
    let limits = Limits::default();
    let mut stream = Stream::new(&limits);
    let mut steps = Vec::new();
    for unit in temporal_units(&data, &limits).unwrap() {
        stream.push(unit, &mut steps).unwrap();
    }
    steps
        .into_iter()
        .filter_map(|s| match s {
            Step::Decode(job) => Some(*job),
            _ => None,
        })
        .collect()
}

fn surfaces() -> Vec<u32> {
    (0..u32::from(SLOTS)).map(|s| 100 + s).collect()
}

#[test]
fn names_each_reference_slot_and_tile() {
    for job in jobs("av1-access-256x144.obu") {
        let b = buffers(&job, &surfaces()).unwrap();
        let p = &b.picture;
        assert_eq!(p.current_frame, 100 + u32::from(job.slot));
        assert_eq!(usize::from(p.frame_width_minus1) + 1, 256);
        match job.names {
            None => assert_eq!(p.ref_frame_map, [INVALID_ID; 8]),
            Some(names) => {
                for (i, &slot) in names.iter().enumerate() {
                    let idx = usize::from(job.header.ref_frame_idx[i]);
                    assert_eq!(p.ref_frame_map[idx], 100 + u32::from(slot));
                }
                assert!(p.ref_frame_map.iter().all(|&s| s != INVALID_ID));
            }
        }
        assert_eq!(b.tiles.len(), job.tiles.len());
    }
}

#[test]
fn places_tiles_by_row_and_column() {
    let job = jobs("av1-tiles-512x256.obu").remove(0);
    let b = buffers(&job, &surfaces()).unwrap();
    assert_eq!((b.picture.tile_cols, b.picture.tile_rows), (2, 2));
    let places: Vec<(u16, u16)> = b
        .tiles
        .iter()
        .map(|t| (t.tile_row, t.tile_column))
        .collect();
    assert_eq!(places, [(0, 0), (0, 1), (1, 0), (1, 1)]);
    for (t, d) in b.tiles.iter().zip(&job.tiles) {
        assert_eq!((t.slice_data_offset, t.slice_data_size), (d.offset, d.size));
    }
}

#[test]
fn describes_superres_and_leaves_grain_out() {
    // The key frame is coded at full width, the frames after it upscaled from 171 samples.
    let job = jobs("av1-superres-256x144.obu").remove(1);
    let p = buffers(&job, &surfaces()).unwrap().picture;
    assert_eq!(
        (p.superres_scale_denominator, p.frame_width_minus1),
        (12, 255)
    );
    assert_ne!(p.pic_info_fields & 1 << 9, 0);
    let job = jobs("av1-grain10-256x144.obu").remove(0);
    let p = buffers(&job, &surfaces()).unwrap().picture;
    assert_eq!(p.bit_depth_idx, 1);
    assert_ne!(p.seq_info_fields & 1 << 15, 0);
    assert_eq!(p.film_grain_info, FilmGrain::NONE);
}

#[test]
fn packs_cdef_strengths_and_restoration_units() {
    let mut cdef = Cdef {
        cdef_damping_minus_3: 0,
        cdef_bits: 1,
        cdef_y_pri_strength: [15, 1, 0, 0, 0, 0, 0, 0],
        cdef_y_sec_strength: [4, 2, 0, 0, 0, 0, 0, 0],
        cdef_uv_pri_strength: [0; 8],
        cdef_uv_sec_strength: [0; 8],
    };
    assert_eq!(&strengths(&cdef, true)[..2], &[15 << 2 | 3, 1 << 2 | 2]);
    cdef.cdef_uv_sec_strength[0] = 1;
    assert_eq!(strengths(&cdef, false)[0], 1);
    let lr = LoopRestoration {
        lr_type: [1, 2, 3],
        frame_restoration_type: [3, 1, 2],
        uses_lr: true,
        uses_chroma_lr: true,
        lr_unit_shift: true,
        lr_unit_extra_shift: false,
        lr_uv_shift: true,
        loop_restoration_size: [128, 64, 64],
    };
    assert_eq!(
        restoration_fields(&lr),
        3 | 1 << 2 | 2 << 4 | 1 << 6 | 1 << 8
    );
}

#[test]
fn refuses_slots_without_surfaces_and_tiles_past_the_data() {
    let mut job = jobs("av1-access-256x144.obu").remove(1);
    assert!(buffers(&job, &surfaces()[..1]).is_err());
    job.tiles[0].size = u32::MAX;
    assert!(buffers(&job, &surfaces()).is_err());
}

#[test]
fn refuses_more_tile_columns_or_rows_than_vaapi_describes() {
    let mut job = jobs("av1-tiles-512x256.obu").remove(0);
    job.header.tile_info.tile_cols = 65;
    let refused = buffers(&job, &surfaces()).unwrap_err();
    assert!(
        matches!(refused, DecodeError::Unsupported(_)),
        "{refused:?}"
    );
    job.header.tile_info.tile_cols = 2;
    job.header.tile_info.tile_rows = 65;
    let refused = buffers(&job, &surfaces()).unwrap_err();
    assert!(
        matches!(refused, DecodeError::Unsupported(_)),
        "{refused:?}"
    );
}
