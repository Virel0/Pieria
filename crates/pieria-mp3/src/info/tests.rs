use super::*;

fn first_frame(name: &str) -> Vec<u8> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/files")
        .join(name);
    let data = std::fs::read(path).unwrap();
    let start = 10
        + data[6..10]
            .iter()
            .fold(0usize, |a, b| a << 7 | usize::from(b & 0x7F));
    let length = Header::parse(&data[start..]).unwrap().frame_length();
    data[start..start + length].to_vec()
}

#[test]
fn reads_ffmpegs_info_frame() {
    // mono-44k-cbr64.mp3: 0.6 s at 44.1 kHz, 26,460 samples, in 24 frames of 1152.
    let info = Info::parse(&first_frame("mono-44k-cbr64.mp3")).unwrap();
    assert_eq!(info.frames, Some(24));
    let (delay, padding) = info.gapless.unwrap();
    assert_eq!(delay, 576);
    assert_eq!(24 * 1152 - delay - padding, 26460);
    assert_eq!(info.trim(24, 1152), Some((1105, 26460)));
}

#[test]
fn an_audio_frame_is_no_info_frame() {
    let data = std::fs::read(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/files/crafted-mixed.mp3"),
    )
    .unwrap();
    assert_eq!(Info::parse(&data[..1044]), None);
}
