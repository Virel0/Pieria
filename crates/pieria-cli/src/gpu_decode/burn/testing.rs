//! Matroska files for the burn-in tests, written by `pieria-mkv`'s writer: a video track of
//! stand-in frames, one subtitle track, and attached files; and an ASS script turned into the
//! CodecPrivate and blocks Matroska stores it as.

use std::ffi::OsString;
use std::io::Cursor;
use std::path::PathBuf;

use pieria_core::Limits;
use pieria_mkv::{
    AttachedFile, Contents, Frame, Interlacing, Lace, Track, TrackKind, Video, Writer,
};

/// A subtitle track to write: its codec, CodecPrivate, DefaultDuration, and blocks as (time,
/// BlockDuration if any, data), in milliseconds.
pub(crate) struct Subtitle {
    pub(crate) codec_id: &'static str,
    pub(crate) private: Vec<u8>,
    pub(crate) default_duration_ns: Option<u64>,
    pub(crate) blocks: Vec<(i64, Option<u64>, Vec<u8>)>,
}

/// A track numbered `number` with nothing set beyond its kind and codec.
pub(crate) fn track(number: u64, kind: TrackKind, codec_id: &str, private: &[u8]) -> Track {
    Track {
        number,
        uid: Some(number),
        kind,
        codec_id: codec_id.to_owned(),
        codec_private: private.to_vec(),
        name: None,
        language: "und".to_owned(),
        enabled: true,
        default: true,
        forced: false,
        hearing_impaired: None,
        visual_impaired: None,
        text_descriptions: None,
        original: None,
        commentary: None,
        default_duration_ns: None,
        codec_delay_ns: 0,
        seek_pre_roll_ns: 0,
        video: (kind == TrackKind::Video).then_some(Video {
            pixel_width: 176,
            pixel_height: 144,
            display_width: None,
            display_height: None,
            display_unit: 0,
            interlacing: Interlacing::Progressive,
            colour: None,
            stereo_mode: 0,
            projection: None,
        }),
        audio: None,
        compression: None,
        encrypted: false,
        chained_compression: false,
        max_block_addition_id: 0,
        block_additions: Vec::new(),
    }
}

fn frame(track: u64, timestamp: i64, duration: Option<u64>, data: Vec<u8>) -> Frame {
    Frame {
        track,
        timestamp,
        keyframe: true,
        duration,
        lace: Lace { index: 0, count: 1 },
        discard_padding: None,
        additions: Vec::new(),
        data,
    }
}

/// A Matroska file in milliseconds: with `video_ms`, a video track (number 1) of 25 stand-in
/// frames 40 ms apart from then on, the first stored second; then `subtitle` (number 2), and
/// `attached` files (name, media type, bytes).
pub(crate) fn matroska(
    video_ms: Option<i64>,
    subtitle: &Subtitle,
    attached: &[(&str, &str, &[u8])],
) -> Vec<u8> {
    let mut tracks = Vec::new();
    if video_ms.is_some() {
        tracks.push(track(1, TrackKind::Video, "V_MPEGH/ISO/HEVC", &[]));
    }
    let mut sub = track(2, TrackKind::Subtitle, subtitle.codec_id, &subtitle.private);
    sub.default_duration_ns = subtitle.default_duration_ns;
    tracks.push(sub);
    let contents = Contents {
        timestamp_scale: 1_000_000,
        title: None,
        date_utc_ns: None,
        duration_ns: None,
        segment_uuid: None,
        prev_uuid: None,
        next_uuid: None,
        tracks: &tracks,
        chapters: &[],
        tags: &[],
    };
    let mut writer = Writer::new(Cursor::new(Vec::new()), &contents, &Limits::default()).unwrap();
    for (uid, (name, media_type, data)) in (1..).zip(attached) {
        let file = AttachedFile {
            uid,
            name,
            media_type,
            description: None,
            data,
        };
        writer.attach(&file).unwrap();
    }
    let mut frames: Vec<Frame> = Vec::new();
    if let Some(start) = video_ms {
        // The second frame is shown first, as a B-frame stored after its reference can be.
        frames.push(frame(1, start + 40, None, vec![0; 8]));
        frames.push(frame(1, start, None, vec![0; 8]));
        frames.extend((2..25).map(|i| frame(1, start + i * 40, None, vec![0; 8])));
    }
    for (at, duration, data) in &subtitle.blocks {
        frames.push(frame(2, *at, *duration, data.clone()));
    }
    // Stored in time order, except that the video's first picture comes after the next, as a
    // B-frame is stored after the picture it refers to: nothing sorts before that one.
    frames.sort_by_key(|f| (f.timestamp.max(video_ms.unwrap_or(i64::MIN) + 40), f.track));
    for f in frames {
        writer.frame(f).unwrap();
    }
    writer.finish().unwrap().into_inner()
}

/// The milliseconds of an ASS time (`h:mm:ss.cc`).
fn ms(time: &str) -> i64 {
    let mut parts = time.split(':');
    let h: i64 = parts.next().unwrap().parse().unwrap();
    let m: i64 = parts.next().unwrap().parse().unwrap();
    let (s, cs) = parts.next().unwrap().split_once('.').unwrap();
    ((h * 60 + m) * 60 + s.parse::<i64>().unwrap()) * 1000 + cs.parse::<i64>().unwrap() * 10
}

/// An ASS or SSA script as Matroska stores it, its events moved `shift_ms` later: the script up
/// to and including the `[Events]` section's `Format:` line as CodecPrivate, then each
/// `Dialogue:` line as a block of its fields from ReadOrder on (ReadOrder, Layer, Style, Name,
/// MarginL, MarginR, MarginV, Effect, Text), timed by the block and its BlockDuration.
pub(crate) fn ass_track(codec_id: &'static str, script: &str, shift_ms: i64) -> Subtitle {
    let mut private = String::new();
    let mut blocks = Vec::new();
    for line in script.lines() {
        let Some(fields) = line.strip_prefix("Dialogue: ") else {
            if blocks.is_empty() {
                private.push_str(line);
                private.push('\n');
            }
            continue;
        };
        let f: Vec<&str> = fields.splitn(10, ',').collect();
        let (start, end) = (ms(f[1]), ms(f[2]));
        let order = blocks.len();
        let data = format!("{order},{},{}", f[0], f[3..].join(","));
        let duration = u64::try_from(end - start).unwrap();
        blocks.push((start + shift_ms, Some(duration), data.into_bytes()));
    }
    Subtitle {
        codec_id,
        private: private.into_bytes(),
        default_duration_ns: None,
        blocks,
    }
}

/// A file saved for one test, removed when dropped.
pub(crate) struct Saved(OsString);

impl std::ops::Deref for Saved {
    type Target = OsString;

    fn deref(&self) -> &OsString {
        &self.0
    }
}

impl Drop for Saved {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// `data` saved under a name of its own in the system's temporary folder.
pub(crate) fn saved(name: &str, data: &[u8]) -> Saved {
    let path: PathBuf =
        std::env::temp_dir().join(format!("pieria-burn-{}-{name}", std::process::id()));
    std::fs::write(&path, data).unwrap();
    Saved(path.into_os_string())
}

/// The crates' folder, for test files of other crates.
pub(crate) fn crates() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..")
}
