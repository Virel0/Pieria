use super::*;

#[test]
fn snaps_nanosecond_frame_durations_to_standard_rates() {
    assert_eq!(snap(1_000_000_000, 41_666_666), (24, 1));
    assert_eq!(snap(1_000_000_000, 41_708_333), (24_000, 1001));
    assert_eq!(snap(1_000_000_000, 16_683_333), (60_000, 1001));
    assert_eq!(snap(1_000_000_000, 40_000_000), (25, 1));
    assert_eq!(
        snap(1_000_000_000, 33_000_000),
        (1000, 33),
        "not a standard rate"
    );
    assert_eq!(snap(50, 2), (25, 1));
}

#[test]
fn works_out_bit_rates() {
    assert_eq!(bit_rate(Some(1_000), Some(1_000_000_000)), Some(8_000));
    assert_eq!(bit_rate(Some(1_000), Some(0)), None);
    assert_eq!(bit_rate(None, Some(1)), None);
}

/// The first frame of the video track of `pieria-cli`'s test file `name`.
fn first_frame(name: &str) -> Vec<u8> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../pieria-cli/tests/files")
        .join(name);
    let file = std::fs::File::open(path).unwrap();
    let limits = Limits::default();
    let mkv = pieria_mkv::read(&file, &limits).unwrap();
    let mut frames = pieria_mkv::first_frames(&file, &mkv, &[1], 1, &limits).unwrap();
    frames.remove(0).data
}

fn described(primaries: u8, transfer: u8, matrix: u8, full_range: Option<bool>) -> Colour {
    Colour {
        primaries,
        transfer,
        matrix,
        full_range,
    }
}

#[test]
fn takes_vp9s_matrix_and_range_from_its_frame_and_the_rest_from_the_container() {
    // The frame says BT.709 at full range: without a container's word, primaries and transfer
    // are unspecified; a container's matrix doesn't override the frame's.
    let bt709 = first_frame("vp9-bt709-full-256x144.webm");
    let f = video::vp9(Some(&bt709), None).unwrap();
    assert_eq!(f.bit_depth, Some(8));
    assert_eq!(f.colour, Some(described(2, 2, 1, Some(true))));
    let container = Some(described(1, 1, 9, Some(false)));
    let f = video::vp9(Some(&bt709), container).unwrap();
    assert_eq!(f.colour, Some(described(1, 1, 1, Some(true))));
    // CS_UNKNOWN leaves the matrix to the container.
    let unknown = first_frame("vp9-altref-256x144.webm");
    let f = video::vp9(Some(&unknown), Some(described(1, 1, 5, None))).unwrap();
    assert_eq!(f.colour, Some(described(1, 1, 5, Some(false))));
    // A frame that isn't a key frame, or doesn't read, tells nothing.
    assert_eq!(video::vp9(Some(&[0x86, 0, 0]), None), None);
    assert_eq!(video::vp9(None, None), None);
}

#[test]
fn keeps_vp9s_range_where_every_colour_code_is_unspecified() {
    let frame = Some(described(2, 2, 2, Some(true)));
    let container = Some(described(2, 2, 2, None));
    assert_eq!(merged_colour(&Codec::Vp9, frame, container), frame);
    // Other codecs' unspecified descriptions give way to the container's.
    assert_eq!(merged_colour(&Codec::H264, frame, container), container);
    assert_eq!(merged_colour(&Codec::Vp9, None, container), container);
}

#[test]
fn reads_a_duration_tags_clock_time() {
    assert_eq!(clock_ns("00:23:37.083000000"), Some(1_417_083_000_000));
    assert_eq!(clock_ns("01:00:00"), Some(3_600_000_000_000));
    assert_eq!(clock_ns("0:00:01.5"), Some(1_500_000_000));
    assert_eq!(clock_ns("123:59:59.999999999"), Some(446_399_999_999_999));
    for bad in [
        "",
        "00:00",
        "00:60:00",
        "00:00:60",
        "00:00:01.",
        "00:00:01.0000000001",
        "00:00:00:00",
        "-1:00:00",
        "+1:00:00",
        "00:00:0x1",
        "99999999999999999999:00:00",
        "5124095576030432:00:00",
    ] {
        assert_eq!(clock_ns(bad), None, "{bad}");
    }
}
