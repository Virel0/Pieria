//! `pieria transcode` of streams no GPU decodes, on one that encodes.

use super::*;

/// The pictures the H.264 in the segment at `path` decodes to.
pub(super) fn decoded_h264(path: &std::path::Path) -> Vec<Vec<u8>> {
    let limits = Limits::default();
    let data = std::fs::read(path).unwrap();
    let ts = pieria_ts::read(&data, &limits).unwrap();
    let mut decoder = pieria_h264::Decoder::new(&limits);
    let mut out = Vec::new();
    let mut sink = |f: &pieria_h264::Frame<'_>| {
        out.push(f.data.to_vec());
        Ok(())
    };
    pieria_ts::each_payload(&data, &ts, 0x100, &limits, |p| {
        for unit in pieria_headers::nal::annex_b(&p.data) {
            decoder.push(unit, &mut sink).unwrap();
        }
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    decoder.finish(&mut sink).unwrap();
    out
}

/// AV1 that no GPU decodes is decoded on the processor, and the VA-API driver that encodes it scales
/// it and changes its depth: every picture once, at its time, and from a later segment on the
/// pictures of the full run.
#[test]
#[ignore = "needs a GPU whose VA-API driver encodes H.264 and processes video, and none that \
            decodes AV1"]
fn scales_av1_the_processor_decoded_through_vaapi() {
    for (input, start, widths) in [
        ("av1-access-256x144.webm", 400 * MS, [128, 342, 256]),
        ("av1-grain10-176x144.webm", 250 * MS, [88, 234, 176]),
    ] {
        let list = format!("0,{start}");
        let heights = [
            (&["--height", "72"][..], 72),
            (&["--height", "192"], 192),
            (&[], 144),
        ];
        for ((flags, height), width) in heights.into_iter().zip(widths) {
            let extra = [&["--codec", "h264", "--qp", "30"], flags].concat();
            let segment = |from| {
                let extra = [&extra[..], &["--from", from]].concat();
                let (dir, summary) = run("va-av1", input, &list, &extra);
                let apis = (summary.decode_api, summary.encode_api, summary.bit_depth);
                assert_eq!(apis, ("cpu", "vaapi", 8), "{input}");
                assert_eq!((summary.width, summary.height), (width, height), "{input}");
                check_ts(&dir, input, &[0, start], from.parse().unwrap(), false);
                let pictures = decoded_h264(&dir.join("seg1.ts"));
                let _ = std::fs::remove_dir_all(dir);
                pictures
            };
            let full = segment("0");
            assert!(!full.is_empty() && full == segment("1"), "{input}");
        }
    }
}
