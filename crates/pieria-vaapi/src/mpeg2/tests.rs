//! MPEG-2 pictures laid out as VA-API takes them, from the jobs of the committed test files.

use super::*;

const SURFACES: [u32; 3] = [100, 101, 102];

/// The pictures of one of `pieria-mpeg2`'s test files.
fn pictures(name: &str) -> Vec<jobs::Job> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../pieria-mpeg2/tests/files")
        .join(name);
    let mut stream = jobs::Stream::new(&Limits::default());
    let mut steps = Vec::new();
    stream
        .push(&std::fs::read(path).unwrap(), &mut steps)
        .unwrap();
    stream.finish(&mut steps).unwrap();
    let job = |s| match s {
        jobs::Step::Decode(job) => Some(*job),
        jobs::Step::Output { .. } => None,
    };
    steps.into_iter().filter_map(job).collect()
}

#[test]
fn each_picture_names_the_surfaces_it_predicts_from() {
    for name in ["progressive.m2v", "interlaced.m2v", "fields.m2v"] {
        let pictures = pictures(name);
        for job in &pictures {
            let p = buffers(job, &SURFACES).unwrap().picture;
            let named = [p.forward_reference_picture, p.backward_reference_picture];
            let real = named.map(|id| SURFACES.contains(&id));
            let (kind, want) = match job.kind {
                PictureType::I => (1, [false, false]),
                PictureType::P => (2, [true, false]),
                PictureType::B => (3, [true, true]),
            };
            assert_eq!((p.picture_coding_type, real), (kind, want), "{name}");
            for (id, real) in named.into_iter().zip(real) {
                assert!(real || id == INVALID_ID);
            }
        }
        assert!(pictures.iter().any(|j| j.kind == PictureType::B), "{name}");
    }
}

#[test]
fn a_picture_without_a_reference_or_a_surface_is_refused() {
    let mut pictures = pictures("progressive.m2v");
    let at = pictures.iter().position(|j| j.kind == PictureType::B);
    let job = &mut pictures[at.unwrap()];
    assert!(buffers(job, &SURFACES).is_ok());
    assert!(buffers(job, &SURFACES[..2]).is_err());
    assert!(buffers(job, &[100, 101, INVALID_ID]).is_err());
    let whole = job.clone();
    job.forward = None;
    assert!(buffers(job, &SURFACES).is_err());
    *job = whole.clone();
    job.backward = None;
    assert!(buffers(job, &SURFACES).is_err());
    *job = whole;
    job.slices.clear();
    assert!(buffers(job, &SURFACES).is_err());
}

#[test]
fn slices_lie_inside_the_data_each_from_its_start_code() {
    for name in ["interlaced.m2v", "fields.m2v"] {
        for job in pictures(name) {
            let b = buffers(&job, &SURFACES).unwrap();
            for (n, s) in b.slices.iter().enumerate() {
                let at = s.slice_data_offset as usize;
                assert_eq!(job.data[at..at + 3], [0, 0, 1]);
                assert_eq!(u32::from(job.data[at + 3]), s.slice_vertical_position + 1);
                assert_eq!(s.slice_vertical_position as usize, n);
                assert_eq!(s.slice_horizontal_position, 0);
                // No extra information in the header: quantiser_scale_code and one bit.
                assert_eq!(s.macroblock_offset, 38);
                let scale = i32::from(job.data[at + 4] >> 3);
                assert_eq!(s.quantiser_scale_code, scale);
            }
            let end = |s: &SliceParameterBuffer| (s.slice_data_offset + s.slice_data_size) as usize;
            assert_eq!(b.slices.last().map(end), Some(job.data.len()));
        }
    }
    let mut job = pictures("progressive.m2v").remove(0);
    let whole = job.slices[0];
    job.slices[0].size = u32::MAX;
    assert!(buffers(&job, &SURFACES).is_err());
    job.slices[0] = whole;
    job.slices[0].header_bits = whole.size * 8;
    assert!(buffers(&job, &SURFACES).is_err());
}

#[test]
fn the_extension_is_packed_as_the_header_declares_it() {
    let coding = Coding {
        f_code: [[1, 2], [3, 15]],
        intra_dc_precision: 2,
        structure: Structure::Bottom,
        top_field_first: false,
        frame_pred_frame_dct: true,
        concealment_motion_vectors: false,
        q_scale_type: true,
        intra_vlc_format: false,
        alternate_scan: true,
        repeat_first_field: false,
        progressive_frame: true,
    };
    assert_eq!(f_code(&coding), 0x123F);
    assert_eq!(extension(&coding, false), 0b1_1010_1010_1010);
    assert_eq!(extension(&coding, true), 0b0_1010_1010_1010);
}

#[test]
fn the_second_field_goes_on_with_its_firsts_surface() {
    let mut steps = Vec::new();
    let mut stream = <Stream as FrontEnd>::new(&Limits::default());
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../pieria-mpeg2/tests/files/fields.m2v"
    );
    stream
        .push(&std::fs::read(path).unwrap(), &mut steps)
        .unwrap();
    stream.finish(&mut steps).unwrap();
    let mut first: Option<u8> = None;
    let mut pairs = 0;
    for step in &steps {
        let Step::Decode(job) = step else { continue };
        assert!(job.format.interlaced);
        let field = job.job.coding.structure != Structure::Frame;
        assert_eq!(job.continues(), first.is_some());
        if let Some(slot) = first.take() {
            assert_eq!(job.job.slot, slot);
            pairs += 1;
        } else if field {
            first = Some(job.job.slot);
        }
    }
    assert!(pairs > 0);
    assert_eq!(
        stream.stats().pictures as usize,
        steps
            .iter()
            .filter(|s| matches!(s, Step::Decode(_)))
            .count()
    );
}

#[test]
fn failures_keep_what_they_say_of_the_stream() {
    let mut stream = <Stream as FrontEnd>::new(&Limits::default());
    // A sequence header with no size.
    let broken = [
        0, 0, 1, 0xB3, 0, 0, 0, 0x13, 0xFF, 0xFF, 0xE0, 0x18, 0, 0, 1, 0xB5,
    ];
    let failed = stream.push(&broken, &mut Vec::new());
    assert!(matches!(failed, Err(DecodeError::Stream(_))));
}
