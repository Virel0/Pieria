//! `gpu-decode --api cpu` on H.264 of 9 and 10 bits a sample.

use super::*;

/// One of `pieria-h264`'s streams of 9 or 10 bits.
fn stream(name: &str) -> PathBuf {
    crates().join("pieria-h264/tests/files/deep").join(name)
}

#[test]
fn writes_ten_bit_h264_as_p010_like_ffmpeg() {
    for name in ["ten-cavlc", "ten-mbaff-cavlc", "ten-low-cabac"] {
        let input = stream(&format!("{name}.264"));
        let (summary, written) = gpu_decode_cpu(&input, "");
        let s = summary.unwrap_or_else(|code| panic!("{name}: {code}"));
        assert_eq!((s.bit_depth, s.pixel_format), (10, "p010"), "{name}");
        let theirs = crcs(&input.with_extension("crc"));
        assert_eq!(s.frames, theirs.len() as u64, "{name}");
        let size = written.len() / theirs.len();
        let ours: Vec<u32> = written.chunks(size).map(crc32).collect();
        assert_eq!(ours, theirs, "{name}");
    }
}

#[test]
fn refuses_h264_whose_depth_changes_part_way() {
    // The summary and the layout of the frames written are the first picture's.
    let eight = std::fs::read(crates().join("pieria-h264/tests/files/cavlc-main.h264")).unwrap();
    let ten = std::fs::read(stream("ten-cavlc.264")).unwrap();
    for (name, stream) in [("up", [&eight, &ten]), ("down", [&ten, &eight])] {
        let name = format!("pieria-depth-{name}-{}.h264", std::process::id());
        let input = std::env::temp_dir().join(name);
        std::fs::write(&input, stream.map(Vec::as_slice).concat()).unwrap();
        let (refused, written) = gpu_decode_cpu(&input, "");
        std::fs::remove_file(&input).unwrap();
        assert_eq!(refused.map(|_| ()), Err(4));
        assert!(written.is_empty());
    }
}

#[test]
fn slices_the_decoder_passes_over_dont_say_the_depth() {
    // A slice of an 8-bit sequence that no picture begins with, then a whole 10-bit stream: cut
    // to its header's first bytes, which name its parameter sets.
    let ten = std::fs::read(stream("ten-cavlc.264")).unwrap();
    let eight = std::fs::read(crates().join("pieria-h264/tests/files/cavlc-main.h264")).unwrap();
    let units = annex_b(&eight);
    let mut data = Vec::new();
    for unit in units
        .iter()
        .filter(|u| matches!(u[0] & 0x1F, 7 | 8))
        .take(2)
    {
        data.extend([&[0, 0, 1], *unit].concat());
    }
    let slice = units.iter().find(|u| u[0] & 0x1F == 5).unwrap();
    data.extend([&[0, 0, 1], &slice[..3]].concat());
    data.extend(&ten);
    let name = format!("pieria-passed-over-{}.h264", std::process::id());
    let input = std::env::temp_dir().join(name);
    std::fs::write(&input, &data).unwrap();
    let (summary, written) = gpu_decode_cpu(&input, "");
    std::fs::remove_file(&input).unwrap();
    let s = summary.unwrap();
    assert_eq!((s.bit_depth, s.profile_idc, s.skipped_slices), (10, 110, 1));
    assert_eq!(written.len(), 8 * 128 * 96 * 3);
}
