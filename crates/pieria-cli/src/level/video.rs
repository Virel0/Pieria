//! The video track a levelled trailer keeps, copied from an MP4 or QuickTime source as it is:
//! its sample description (H.264's `avcC` or HEVC's `hvcC`, with any `colr`, `pasp` or `btrt`
//! box beside it), each sample's size, duration, composition offset and sync flag, and its edit
//! list's start, and its display matrix.

use pieria_core::{Error, Limits};
use pieria_fmp4::{ExtraBox, SampleEntry, TrackSetup, VideoCodec};
use pieria_mp4::{EntryKind, Movie, Track};

/// Boxes copied from the source's sample description, after the codec's configuration.
const KEPT: [&[u8; 4]; 3] = [b"colr", b"pasp", b"btrt"];

/// The track ID the video gets.
pub(super) const VIDEO_ID: u32 = 1;

/// A video track's samples, as copied.
#[derive(Debug, Default)]
pub(super) struct Video {
    pub(super) setup: Option<TrackSetup>,
    pub(super) offsets: Vec<u64>,
    pub(super) sizes: Vec<u32>,
    pub(super) durations: Vec<u32>,
    pub(super) composition: Vec<i32>,
    pub(super) sync: Vec<bool>,
    /// Each sample's decode time, in the track's ticks.
    pub(super) times: Vec<u64>,
    pub(super) skip: u64,
    /// The empty edits before the track's first shown one, in its ticks: a picture that starts
    /// late.
    pub(super) delay: u64,
    /// How its pictures are turned to be shown, where the source says.
    pub(super) matrix: Option<[i32; 9]>,
}

/// How long `track`'s edit list shows nothing before it first shows its media, at `rate` ticks a
/// second: its leading empty edits, which count in `movie_timescale`.
pub(super) fn leading_empty(track: &Track, movie_timescale: u32, rate: u32) -> u64 {
    let empty: u64 = track
        .edits
        .iter()
        .take_while(|e| e.media_time.is_none())
        .map(|e| e.duration)
        .fold(0, u64::saturating_add);
    let ticks = u128::from(empty) * u128::from(rate) / u128::from(movie_timescale.max(1));
    u64::try_from(ticks).unwrap_or(u64::MAX)
}

/// The first enabled video track of `movie` that is H.264 or HEVC.
pub(super) fn track(movie: &Movie) -> Option<&Track> {
    movie.tracks.iter().find(|t| {
        &t.handler.bytes() == b"vide"
            && t.entries
                .first()
                .is_some_and(|e| matches!(e.kind, EntryKind::Video { .. }) && config(e).is_some())
    })
}

/// The codec configuration box a video entry carries, if it's one Pieria copies.
fn config(entry: &pieria_mp4::Entry) -> Option<VideoCodec> {
    if let Some(avcc) = entry.atom(b"avcC") {
        return Some(VideoCodec::Avc {
            config: avcc.to_vec(),
        });
    }
    entry.atom(b"hvcC").map(|hvcc| VideoCodec::Hevc {
        config: hvcc.to_vec(),
        dolby_vision: None,
    })
}

/// The samples of `track` of `movie`, read from its sample tables within `limits`.
pub(super) fn read(movie: &Movie, track: &Track, limits: &Limits) -> Result<Video, Error> {
    let unsupported = |what| Error::Unsupported { at: 0, what };
    let entry = track
        .entries
        .first()
        .ok_or(unsupported("a video track without a sample description"))?;
    let codec = config(entry).ok_or(unsupported("copying video other than H.264 or HEVC"))?;
    let EntryKind::Video { width, height, .. } = entry.kind else {
        return Err(unsupported("a video track without a video description"));
    };
    let extra = KEPT
        .iter()
        .filter_map(|kind| {
            entry.atom(kind).map(|body| ExtraBox {
                kind: **kind,
                body: body.to_vec(),
            })
        })
        .collect();
    let mut video = Video {
        setup: Some(TrackSetup {
            id: VIDEO_ID,
            timescale: track.timescale,
            language: None,
            entry: SampleEntry::Video {
                width,
                height,
                codec,
            },
            extra,
        }),
        skip: track.edits.iter().find_map(|e| e.media_time).unwrap_or(0),
        delay: leading_empty(track, movie.timescale, track.timescale),
        ..Video::default()
    };
    let durations = track
        .sample_tables
        .times
        .iter()
        .flat_map(|run| std::iter::repeat_n(run.duration, run.count as usize));
    let samples = pieria_mp4::samples(&track.sample_tables)?;
    for (sample, duration) in samples.zip(durations) {
        let sample = sample?;
        let count = u64::try_from(video.sizes.len()).unwrap_or(u64::MAX);
        limits.elements(count.saturating_add(1), sample.offset)?;
        let offset = sample.presentation_time - i64::try_from(sample.decode_time).unwrap_or(0);
        video.offsets.push(sample.offset);
        video.sizes.push(sample.size);
        video.durations.push(duration);
        video.composition.push(
            i32::try_from(offset).map_err(|_| unsupported("a composition offset out of range"))?,
        );
        video.sync.push(sample.sync);
        video.times.push(sample.decode_time);
    }
    if video.sizes.is_empty() {
        return Err(unsupported("a video track without samples"));
    }
    Ok(video)
}
