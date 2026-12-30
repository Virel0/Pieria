//! MPEG-2's pictures laid out as NVDEC takes them: from `pieria-mpeg2`'s test streams, checked against
//! what their headers were made with, and from jobs changed by hand.

use super::*;
use crate::nvdec::units::check;

/// `pieria-mpeg2`'s test stream `name`.
fn file(name: &str) -> Vec<u8> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../pieria-mpeg2/tests/files")
        .join(name);
    std::fs::read(path).unwrap()
}

/// Every picture to decode of the test stream `name`.
fn jobs(name: &str) -> Vec<jobs::Job> {
    let mut stream = jobs::Stream::checked(&Limits::default());
    let mut steps = Vec::new();
    stream.push(&file(name), &mut steps).unwrap();
    stream.finish(&mut steps).unwrap();
    let decoded = steps.into_iter().filter_map(|s| match s {
        jobs::Step::Decode(job) => Some(*job),
        jobs::Step::Output { .. } => None,
    });
    decoded.collect()
}

/// Every surface holding a picture.
fn held() -> Places {
    let mut places = Places::new();
    for slot in 0..SLOTS {
        places.decoded(slot, SLOTS);
    }
    places
}

#[test]
fn a_sequences_sizes_are_its_coded_ones_and_what_it_shows() {
    let of = |name| Job::from(jobs(name).remove(0)).format;
    let odd = of("odd-49x37.m2v");
    assert_eq!((odd.coded_extent, odd.crop), ([64, 48], [0, 0, 49, 37]));
    assert_eq!((odd.bit_depth, odd.slots, odd.interlaced), (8, 3, false));
    // Main profile, whose identifier is 4 (Table 8-2).
    assert_eq!((odd.codec, odd.profile_idc), (Codec::Mpeg2, 4));
    // An interlaced sequence's height is whole pairs of macroblock rows (6.3.3).
    let interlaced = of("interlaced.m2v");
    assert_eq!(interlaced.coded_extent, [64, 64]);
    assert!(interlaced.interlaced);
}

#[test]
fn each_kind_of_picture_names_the_surfaces_it_predicts_from() {
    let (mut kinds, places) = ([0; 3], held());
    for job in jobs("progressive.m2v") {
        let p = parameters(&job, &places).unwrap();
        let named = [p.forward_ref_idx, p.backward_ref_idx];
        assert!(named.iter().all(|&s| s != i32::from(job.slot)));
        let absent = named.map(|s| s == -1);
        assert_eq!(
            (p.picture_coding_type, absent),
            match job.kind {
                PictureType::I => (1, [true, true]),
                PictureType::P => (2, [false, true]),
                PictureType::B => (3, [false, false]),
            }
        );
        let picture = Job::from(job.clone()).picture(&places).unwrap();
        assert_eq!(picture.field, None);
        assert_eq!(picture.reference, job.kind != PictureType::B);
        assert_eq!(picture.intra, job.kind == PictureType::I);
        kinds[p.picture_coding_type as usize - 1] += 1;
    }
    assert!(kinds.iter().all(|&n| n > 0), "{kinds:?}");
}

/// `alternate.m2v` was encoded with all of these, and with matrices of its own (`make.sh` has them row
/// by row).
#[test]
fn the_pictures_flags_and_matrices_are_the_streams() {
    let p = parameters(&jobs("alternate.m2v")[0], &held()).unwrap();
    assert_eq!((p.alternate_scan, p.intra_vlc_format), (1, 1));
    assert_eq!((p.q_scale_type, p.intra_dc_precision), (1, 2));
    assert_eq!(
        (p.full_pel_forward_vector, p.full_pel_backward_vector),
        (0, 0)
    );
    let intra = p.quant_matrix_intra;
    assert_eq!(intra[..8], [8, 12, 14, 16, 18, 20, 22, 24]);
    assert_eq!([intra[8], intra[16], intra[24]], [12, 14, 16]);
    assert_eq!(intra[56..], [24, 26, 28, 30, 32, 34, 36, 38]);
    let inter = p.quant_matrix_inter;
    assert_eq!(inter[..8], [20; 8]);
    assert_eq!(inter[16..24], [20, 20, 24, 24, 24, 24, 24, 24]);
    assert_eq!(inter[56..], [20, 20, 24, 24, 28, 28, 32, 32]);
}

#[test]
fn a_frames_two_fields_go_to_one_surface() {
    let (places, mut first) = (held(), None);
    let mut pairs = 0;
    for job in jobs("fields.m2v") {
        let picture = Job::from(job.clone()).picture(&places).unwrap();
        let p = parameters(&job, &places).unwrap();
        let Some(field) = picture.field else {
            assert_eq!(first, None, "a frame between two fields");
            continue;
        };
        assert_eq!(field.bottom, job.coding.structure == Structure::Bottom);
        // Flags only a frame picture has.
        assert_eq!((p.top_field_first, p.frame_pred_frame_dct), (0, 0));
        assert_eq!(field.second, first.is_some());
        match first.take() {
            Some(before) => {
                assert_eq!(before, (job.slot, !field.bottom));
                pairs += 1;
            }
            None => first = Some((job.slot, field.bottom)),
        }
    }
    assert!(pairs > 1);
}

/// The first frame's second field is a P-picture: with no frame before, only the first field is there to
/// refer to, on its own surface.
#[test]
fn a_second_field_may_refer_to_its_own_surface() {
    let job = jobs("fields.m2v").remove(1);
    assert!(job.second_field && job.kind == PictureType::P);
    let p = parameters(&job, &held()).unwrap();
    assert_eq!(p.forward_ref_idx, i32::from(job.slot));
    // No other picture may, nor a second field before its first.
    let mut whole = job.clone();
    whole.second_field = false;
    assert!(parameters(&whole, &held()).is_err());
    assert!(parameters(&job, &Places::new()).is_err());
}

#[test]
fn refuses_surfaces_and_slices_it_cannot_hold() {
    let jobs = jobs("progressive.m2v");
    let job = jobs.iter().find(|j| j.kind == PictureType::P).unwrap();
    assert!(check(&Job::from(job.clone())).is_ok());
    let changes: [fn(&mut jobs::Job); 6] = [
        |j| j.slot = SLOTS,
        |j| j.forward = Some(SLOTS),
        |j| j.forward = None,
        |j| j.backward = Some(1),
        |j| j.slices.clear(),
        |j| j.data.truncate(j.slices[1].offset as usize),
    ];
    for (n, change) in changes.iter().enumerate() {
        let mut job = job.clone();
        change(&mut job);
        let refused = check(&Job::from(job));
        assert!(matches!(refused, Err(Error::Driver(_))), "{n}: {refused:?}");
    }
    // A reference no picture was decoded into.
    assert!(parameters(job, &Places::new()).is_err());
}

#[test]
fn chroma_of_422_and_mpeg_1_are_refused_as_unsupported() {
    for name in ["yuv422.m2v", "mpeg1.m2v"] {
        let mut stream = <Stream as Front>::new(&Limits::default());
        let refused = stream.push(&file(name), &mut Vec::new());
        assert!(
            matches!(refused, Err(Error::Decode(DecodeError::Unsupported(_)))),
            "{name}: {refused:?}"
        );
    }
}
