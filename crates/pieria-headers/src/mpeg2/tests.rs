//! The bytes here are from ffmpeg's MPEG-2 encodes made for `docs/observations/mpeg2-video.md`:
//! each sequence header with its extensions, then the first picture's header and coding
//! extension.

use super::*;

fn hex(s: &str) -> Vec<u8> {
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
        .collect()
}

const PICTURE: &str = "00000100000ffff8000001b58ffff3418000";
const INTERLACED_PICTURE: &str = "00000100000ffff8000001b58ffff3800000";

fn sequence(header: &str, picture: &str) -> Mpeg2Sequence {
    find_sequence(&hex(&format!("{header}{picture}")))
        .unwrap()
        .unwrap()
}

#[test]
fn reads_size_rate_profile_and_colour() {
    // 720x576, 25 fps, square pixels, Main@Main, 4:2:0, progressive; BT.709 primaries,
    // SMPTE 170M transfer, BT.470 BG matrix.
    let s = sequence(
        "000001b32d024013ffffe018000001b5148a00010000000001b52b0106050b421200000001b800080040",
        PICTURE,
    );
    assert_eq!((s.width, s.height, s.frame_rate), (720, 576, Some((25, 1))));
    assert_eq!(s.profile_and_level, Some(0x48));
    assert_eq!(profile_name(0x48), Some("Main"));
    assert_eq!(s.chroma_format, Some(1));
    assert_eq!(s.colour, Some((1, 6, 5)));
    assert_eq!(
        (s.sample_aspect_ratio(), s.interlaced()),
        (Some((1, 1)), Some(false))
    );
}

#[test]
fn reads_the_frame_rate_extension_aspect_and_4_2_2() {
    // 15 fps: code 3 (25) times 3/5.
    let s = sequence(
        "000001b32d024013ffffe018000001b5148a00010044000001b800080040",
        PICTURE,
    );
    assert_eq!(s.frame_rate, Some((75, 5)));
    // A 2.21:1 picture of 720x576: pixels of 221:125.
    let s = sequence(
        "000001b32d024043ffffe018000001b5148a00010000000001b800080040",
        PICTURE,
    );
    assert_eq!(s.sample_aspect_ratio(), Some((221, 125)));
    // The 4:2:2 profile.
    let s = sequence(
        "000001b32d024013ffffe018000001b5185c00010000000001b800080040",
        PICTURE,
    );
    assert_eq!(s.chroma_format, Some(2));
    assert_eq!(s.profile_and_level.and_then(profile_name), Some("4:2:2"));
}

#[test]
fn tells_interlaced_video_from_the_sequence_and_its_first_picture() {
    let s = sequence(
        "000001b32d024013ffffe018000001b5148200010000000001b800080040",
        INTERLACED_PICTURE,
    );
    assert_eq!(
        (s.progressive_sequence, s.progressive_frame),
        (Some(false), Some(false))
    );
    assert_eq!(s.interlaced(), Some(true));
    // Without the picture, as Matroska's and MP4's setup data carry it, unknown.
    let s = find_sequence(&hex(
        "000001b32d024013ffffe018000001b5148200010000000001b800080040",
    ))
    .unwrap()
    .unwrap();
    assert_eq!(s.interlaced(), None);
}

#[test]
fn leaves_unobserved_codes_unknown_and_refuses_what_it_cant_read() {
    // Rate code 9, aspect code 5, profile 2.
    let s = sequence("000001b32d024059ffffe018", "");
    assert_eq!((s.frame_rate, s.sample_aspect_ratio()), (None, None));
    assert_eq!(profile_name(0x28), None);
    assert_eq!(profile_name(0x8A), None);
    // No sequence header at all.
    assert_eq!(find_sequence(&hex("000001b800080040")).unwrap(), None);
    // No size, a size extension, and a header cut short.
    assert!(find_sequence(&hex("000001b300000013")).is_err());
    assert!(find_sequence(&hex("000001b32d024013ffffe018000001b5148a40010000")).is_err());
    assert!(find_sequence(&hex("000001b32d02")).is_err());
}

#[test]
fn tells_i_pictures() {
    // The first picture of an encode, an I-picture, and a later P-picture's header.
    assert!(starts_keyframe(&hex(&format!(
        "000001b32d024013ffffe018000001b800080040{PICTURE}"
    ))));
    assert!(!starts_keyframe(&hex("0000010000570000")));
    assert!(!starts_keyframe(&hex("000001b800080040")));
}

#[test]
fn tells_b_pictures() {
    assert!(starts_b_picture(&hex("000001b8000800400000010000dfffc0")));
    assert!(!starts_b_picture(&hex("0000010000570000")));
    assert!(!starts_b_picture(&hex(PICTURE)));
    assert!(!starts_b_picture(&hex("000001b800080040")));
}

#[test]
fn applies_only_the_first_sequence_extension() {
    // A sequence header has one sequence extension; a stream that repeats it (here 20 times,
    // as the fuzzer found) must neither compound the frame rate nor overflow it.
    let extension = "000001b5148a00010044";
    let header = format!(
        "000001b32d024013ffffe018{}000001b800080040",
        extension.repeat(20)
    );
    assert_eq!(sequence(&header, PICTURE).frame_rate, Some((75, 5)));
}

#[test]
fn reads_mpeg_1s_header_whose_aspect_code_is_a_pixels_shape() {
    // ffmpeg's encode of 64x48 at 30000/1001 for pixels of 12:11: code 8, 178:163 to ffprobe.
    let header = "000001b304003084ffffe018";
    let group = "000001b800080040";
    let s = sequence(header, &format!("{group}00000100000ffff8"));
    assert_eq!((s.width, s.height), (64, 48));
    assert_eq!((s.mpeg1, s.frame_rate), (Some(true), Some((30_000, 1001))));
    assert_eq!(s.sample_aspect_ratio(), Some((178, 163)));
    assert_eq!((s.interlaced(), s.profile_and_level), (Some(false), None));
    // The same with MPEG-2's extension after it, a code of no shape there; and with nothing after.
    let s = sequence(&format!("{header}000001b5148a00010000"), PICTURE);
    assert_eq!((s.mpeg1, s.sample_aspect_ratio()), (Some(false), None));
    assert_eq!(sequence(header, "").mpeg1, None);
    // Codes 0 and 15 have no shape.
    for code in ["0", "f"] {
        let s = sequence(&format!("000001b3040030{code}4ffffe018"), group);
        assert_eq!((s.mpeg1, s.sample_aspect_ratio()), (Some(true), None));
    }
}
