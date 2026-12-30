use pieria_core::Limits;
use pieria_headers::nal::annex_b;

use super::*;
use crate::nvdec::h264::tests::{jobs, jobs_of, stream};

/// The picture parameter set the slice refers to: CAVLC, one reference, no weights, the deblocking
/// filter's control and nothing else.
const PPS: [u8; 4] = [0x68, 0xce, 0x3c, 0x80];

/// Streams of every kind a gap can come in: frames alone and pairs of macroblocks of fields, windows,
/// and pictures counted in order or by their places.
const STREAMS: [&str; 6] = [
    "pyramid-176x144.h264",
    "mbaff-176x144.h264",
    "h264-baseline-174x142.h264",
    "h264-cavlc-176x144.h264",
    "h264-window-160x128.h264",
    "h264-gaps-176x144.h264",
];

/// The first picture of the stream `name`, the picture that repeats it, and that picture's
/// parameters for NVDEC.
fn repeated(name: &str) -> (Vec<Vec<u8>>, H264PicParams) {
    let job = &jobs(name)[1];
    let mut places = Places::new();
    for slot in 0..job.format.slots {
        places.decoded(slot, job.format.slots);
    }
    let first = jobs(name)[0].slot;
    let (parameters, slice) = unchanged(job, first, &places).unwrap();
    let data = stream(name);
    let units = annex_b(&data).into_iter();
    // Up to the first slice of a picture that isn't an IDR one.
    let first = units.take_while(|unit| unit[0] & 31 != 1);
    let mut units: Vec<Vec<u8>> = first.map(<[u8]>::to_vec).collect();
    units.push(PPS.to_vec());
    assert_eq!(slice[..3], [0, 0, 1]);
    units.push(slice[3..].to_vec());
    (units, parameters)
}

#[test]
fn decodes_to_the_picture_before_it() {
    for name in STREAMS {
        let mut decoder = pieria_h264::Decoder::new(&Limits::default());
        let mut pictures = Vec::new();
        let mut sink = |frame: &pieria_h264::Frame<'_>| {
            let mut picture = Vec::new();
            frame.pack(&mut picture);
            pictures.push(picture);
            Ok(())
        };
        for unit in repeated(name).0 {
            decoder.push(&unit, &mut sink).unwrap();
        }
        decoder.finish(&mut sink).unwrap();
        // It says of every macroblock that it's skipped: the decoder had none to stand in for.
        let stats = decoder.stats();
        let faults = [stats.damaged_slices, stats.concealed_macroblocks];
        assert_eq!(faults, [0, 0], "{name}");
        assert_eq!(pictures.len(), 2, "{name}");
        assert!(pictures[0] == pictures[1], "{name}");
    }
}

#[test]
fn has_the_parameters_its_headers_say() {
    for name in STREAMS {
        let (units, given) = repeated(name);
        let read = jobs_of(&units.iter().map(Vec::as_slice).collect::<Vec<_>>());
        let [first, second] = &read[..] else {
            panic!("{name}: {} pictures", read.len())
        };
        let mut places = Places::new();
        places.decoded(first.slot, first.format.slots);
        let read = parameters(second, &places).unwrap();
        // The scaling lists a stream's own picture parameter set may bring aren't used.
        let read = H264PicParams {
            curr_field_order_cnt: ORDER,
            weight_scale_4x4: given.weight_scale_4x4,
            weight_scale_8x8: given.weight_scale_8x8,
            dpb: given.dpb,
            ..read
        };
        assert_eq!(given, read, "{name}");
        assert_eq!(second.references.len(), 1, "{name}");
        assert_eq!(given.dpb[0].pic_idx, i32::from(second.references[0].slot));
    }
}

#[test]
fn keeps_start_codes_out_of_its_data() {
    let mut bits = Bits(1);
    for value in [0, 0, 1, 0, 0, 0] {
        bits.put(value, 8);
    }
    let unit = bits.unit();
    assert_eq!(unit, [0, 0, 1, 0x61, 0, 0, 3, 1, 0, 0, 3, 0, 0x80]);
}
