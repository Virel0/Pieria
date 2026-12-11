use super::*;

fn segment(kind: u8, body: &[u8]) -> Vec<u8> {
    let mut out = vec![kind];
    out.extend_from_slice(&(body.len() as u16).to_be_bytes());
    out.extend_from_slice(body);
    out
}

/// A PGS display set on a 64 × 32 frame: an epoch showing object 7, `width` × `height` pixels
/// of colour 0, or showing nothing.
fn display_set(object: Option<(u16, u16)>) -> Vec<u8> {
    let Some((width, height)) = object else {
        let pcs = [0, 64, 0, 32, 0x10, 0, 0, 0x80, 0, 0, 0];
        return [segment(0x16, &pcs), segment(0x80, &[])].concat();
    };
    let pcs = [
        0, 64, 0, 32, 0x10, 0, 0, 0x80, 0, 0, 1, 0, 7, 0, 0, 0, 0, 0, 0,
    ];
    let mut ods = vec![0, 7, 0, 0xC0, 0, 0, 0];
    ods.extend_from_slice(&width.to_be_bytes());
    ods.extend_from_slice(&height.to_be_bytes());
    ods.extend(std::iter::repeat_n([0, 0], usize::from(height)).flatten());
    let length = (ods.len() - 7) as u32;
    ods[4..7].copy_from_slice(&length.to_be_bytes()[1..]);
    [segment(0x16, &pcs), segment(0x15, &ods), segment(0x80, &[])].concat()
}

/// Feeds `packets` (time and duration in seconds, data) to a PGS decoder within `limits`,
/// saving into a fresh folder, and gives the list.
fn run(name: &str, limits: Limits, packets: &[(i64, Option<i64>, Vec<u8>)]) -> serde_json::Value {
    let dir = std::env::temp_dir().join(format!(
        "pieria-pictures-unit-{}-{name}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut output = Output {
        dir: &dir,
        listed: Vec::new(),
        last: None,
        skipped: 0,
        skipped_pictures: 0,
        limits,
    };
    let mut decoder = Decoder::Pgs(Pgs::new(limits));
    for (start, duration, data) in packets {
        let packet = Packet {
            pts_ns: start * 1_000_000_000,
            duration_ns: duration.map(|d| d * 1_000_000_000),
            data,
        };
        output.packet(&mut decoder, &packet).unwrap();
    }
    let listed = output.finish();
    std::fs::remove_dir_all(&dir).unwrap();
    listed
}

fn ends(listed: &serde_json::Value) -> Vec<serde_json::Value> {
    listed["pictures"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["end_ns"].clone())
        .collect()
}

#[test]
fn ends_each_picture_by_the_next_start() {
    let s = 1_000_000_000_i64;
    // Durations of 5 s overlap the next picture at 1 s; the last keeps its own end.
    let listed = run(
        "ends",
        Limits::default(),
        &[
            (0, Some(5), display_set(Some((4, 2)))),
            (1, Some(5), display_set(None)),
            (2, Some(1), display_set(Some((4, 2)))),
        ],
    );
    assert_eq!(
        ends(&listed),
        [
            serde_json::json!(s),
            serde_json::json!(2 * s),
            serde_json::json!(3 * s)
        ]
    );
    // Without durations, every picture but the last ends at the next start.
    let listed = run(
        "until-next",
        Limits::default(),
        &[
            (0, None, display_set(Some((4, 2)))),
            (1, None, display_set(None)),
        ],
    );
    assert_eq!(
        ends(&listed),
        [serde_json::json!(s), serde_json::Value::Null]
    );
}

#[test]
fn skips_a_picture_too_large_to_save_and_goes_on() {
    // 2000 × 1000 indexed pixels fit in 4 MiB, but as RGBA they take 8 MB.
    let limits = Limits {
        max_allocation: 4 << 20,
        ..Limits::default()
    };
    let listed = run(
        "large",
        limits,
        &[
            (0, None, display_set(Some((4, 2)))),
            (1, None, display_set(Some((2000, 1000)))),
            (2, None, display_set(Some((4, 2)))),
        ],
    );
    assert_eq!(listed["skipped_pictures"], 1);
    let pictures = listed["pictures"].as_array().unwrap();
    assert_eq!(pictures.len(), 2);
    // The skipped picture still ends the one before it.
    assert_eq!(pictures[0]["end_ns"], 1_000_000_000_i64);
    assert_eq!(pictures[1]["rects"][0]["file"], "1-0.png");
}

#[test]
fn lasts_a_matroska_tracks_default_duration_without_a_block_duration() {
    let shown = display_set(Some((4, 2)));
    let track = crate::testing::Subtitle {
        codec_id: "S_HDMV/PGS",
        private: Vec::new(),
        default_duration_ns: Some(250_000_000),
        blocks: vec![(1_000, None, shown.clone()), (3_000, Some(500), shown)],
    };
    let mkv = crate::testing::matroska(None, &track, &[]);
    let path = crate::testing::saved("pictures-default.mkv", &mkv);
    let file = std::fs::File::open(&*path).unwrap();
    let dir = std::env::temp_dir().join(format!("pieria-pictures-default-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let limits = Limits::default();
    let mut output = Output {
        dir: &dir,
        listed: Vec::new(),
        last: None,
        skipped: 0,
        skipped_pictures: 0,
        limits,
    };
    matroska(&file, 1, 0, &mut output, &limits).unwrap();
    let listed = output.finish();
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(ends(&listed), [1_250_000_000_i64, 3_500_000_000]);
}
