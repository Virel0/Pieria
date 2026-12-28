//! Matroska files for the subtitle tests, written by `pieria-mkv`'s writer: video tracks of
//! stand-in frames, subtitle tracks, and attached files; and an ASS script turned into the
//! CodecPrivate and blocks Matroska stores it as.

use std::ffi::OsString;
use std::io::Cursor;
use std::path::PathBuf;

use pieria_core::Limits;
use pieria_mkv::{
    AttachedFile, Contents, Frame, Interlacing, Lace, Track, TrackKind, Video, Writer,
};

pub(crate) mod av1;
pub(crate) mod h264;
pub(crate) mod h265;

/// A subtitle track to write: its codec, CodecPrivate, DefaultDuration, and blocks as (time,
/// BlockDuration if any, data), in milliseconds.
#[derive(Clone)]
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

pub(crate) fn frame(track: u64, timestamp: i64, duration: Option<u64>, data: Vec<u8>) -> Frame {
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

/// A video track to write: its codec, CodecPrivate, and frames as stored (time in
/// milliseconds, data).
pub(crate) struct VideoTrack {
    pub(crate) codec_id: &'static str,
    pub(crate) private: Vec<u8>,
    pub(crate) frames: Vec<(i64, Vec<u8>)>,
}

impl VideoTrack {
    /// 25 stand-in H.264 frames 40 ms apart from `start_ms`, the first stored second, as a
    /// B-frame is stored after the picture it refers to.
    pub(crate) fn from(start_ms: i64) -> Self {
        let mut frames = vec![(start_ms + 40, vec![0; 8]), (start_ms, vec![0; 8])];
        frames.extend((2..25).map(|i| (start_ms + i * 40, vec![0; 8])));
        Self {
            codec_id: "V_MPEG4/ISO/AVC",
            private: Vec::new(),
            frames,
        }
    }
}

/// What a Matroska file holds, in milliseconds: its title, its video tracks (numbered from 1),
/// then its subtitle tracks, then its attached files (name, media type, bytes).
#[derive(Default)]
pub(crate) struct Built<'a> {
    pub(crate) title: Option<&'a str>,
    /// The segment's Duration in nanoseconds, if not where the last frame ends.
    pub(crate) duration_ns: Option<u64>,
    pub(crate) videos: Vec<VideoTrack>,
    pub(crate) subtitles: Vec<Subtitle>,
    pub(crate) attached: &'a [(&'a str, &'a str, &'a [u8])],
}

/// A Matroska file in milliseconds: with `video_ms`, a video track of [`VideoTrack::from`] it;
/// then `subtitle`, and `attached` files (name, media type, bytes).
pub(crate) fn matroska(
    video_ms: Option<i64>,
    subtitle: &Subtitle,
    attached: &[(&str, &str, &[u8])],
) -> Vec<u8> {
    write(&Built {
        title: None,
        duration_ns: None,
        videos: video_ms.into_iter().map(VideoTrack::from).collect(),
        subtitles: vec![subtitle.clone()],
        attached,
    })
}

/// A Matroska file of one video track of `codec_id` and `size`, configured by `private`, whose
/// `frames` are stored in the order given, each with its time in milliseconds and whether it is
/// a keyframe.
pub(crate) fn video_matroska(
    (codec_id, private): (&str, &[u8]),
    size: [u64; 2],
    frames: Vec<(i64, bool, Vec<u8>)>,
) -> Vec<u8> {
    let mut video = track(1, TrackKind::Video, codec_id, private);
    if let Some(v) = video.video.as_mut() {
        (v.pixel_width, v.pixel_height) = (size[0], size[1]);
    }
    let contents = Contents {
        timestamp_scale: 1_000_000,
        title: None,
        date_utc_ns: None,
        duration_ns: None,
        segment_uuid: None,
        prev_uuid: None,
        next_uuid: None,
        tracks: &[video],
        chapters: &[],
        tags: &[],
    };
    let mut writer = Writer::new(Cursor::new(Vec::new()), &contents, &Limits::default()).unwrap();
    for (at, keyframe, data) in frames {
        let frame = Frame {
            keyframe,
            ..frame(1, at, None, data)
        };
        writer.frame(frame).unwrap();
    }
    writer.finish().unwrap().into_inner()
}

/// The Matroska file `built` describes. Frames are stored in time order, each track's in the
/// order given: a frame stored before one of an earlier time sorts as that one.
pub(crate) fn write(built: &Built<'_>) -> Vec<u8> {
    let mut tracks = Vec::new();
    let mut frames: Vec<(i64, Frame)> = Vec::new();
    for (number, v) in (1..).zip(&built.videos) {
        tracks.push(track(number, TrackKind::Video, v.codec_id, &v.private));
        let mut latest = i64::MIN;
        for (at, data) in &v.frames {
            latest = latest.max(*at);
            frames.push((latest, frame(number, *at, None, data.clone())));
        }
    }
    let first = built.videos.len() as u64 + 1;
    for (number, sub) in (first..).zip(&built.subtitles) {
        let mut entry = track(number, TrackKind::Subtitle, sub.codec_id, &sub.private);
        entry.default_duration_ns = sub.default_duration_ns;
        tracks.push(entry);
        for (at, duration, data) in &sub.blocks {
            frames.push((*at, frame(number, *at, *duration, data.clone())));
        }
    }
    let contents = Contents {
        timestamp_scale: 1_000_000,
        title: built.title,
        date_utc_ns: None,
        duration_ns: built.duration_ns,
        segment_uuid: None,
        prev_uuid: None,
        next_uuid: None,
        tracks: &tracks,
        chapters: &[],
        tags: &[],
    };
    let mut writer = Writer::new(Cursor::new(Vec::new()), &contents, &Limits::default()).unwrap();
    for (uid, (name, media_type, data)) in (1..).zip(built.attached) {
        let file = AttachedFile {
            uid,
            name,
            media_type,
            description: None,
            data,
        };
        writer.attach(&file).unwrap();
    }
    frames.sort_by_key(|(at, f)| (*at, f.track));
    for (_, f) in frames {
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

/// `data` saved under a name of its own in the system's temporary folder, numbered so tests
/// running at once never share one.
pub(crate) fn saved(name: &str, data: &[u8]) -> Saved {
    static SAVED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = SAVED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let path: PathBuf =
        std::env::temp_dir().join(format!("pieria-burn-{}-{n}-{name}", std::process::id()));
    std::fs::write(&path, data).unwrap();
    Saved(path.into_os_string())
}

/// The crates' folder, for test files of other crates.
pub(crate) fn crates() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..")
}
