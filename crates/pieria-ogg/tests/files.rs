//! Reads the Ogg files `tests/files/make.sh` made with ffmpeg and checks every stream's packets
//! against ffprobe's packet listing (`ffprobe -show_packets`) for the same file: how many audio
//! packets each stream has and how many bytes they hold, noted beside each check. ffprobe lists
//! only audio packets, so the headers each codec starts with are counted apart.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "a test stops at the first surprise"
)]

use pieria_core::Limits;
use pieria_ogg::{
    OggCodec, OggReader, flac_stream_start, identify, last_granule, link_end, seek_granule,
};

/// What one logical stream held.
#[derive(Debug, Default, PartialEq)]
struct Stream {
    serial: u32,
    codec: Option<OggCodec>,
    headers: usize,
    packets: usize,
    bytes: usize,
    last_granule: Option<u64>,
}

fn file(name: &str) -> Vec<u8> {
    std::fs::read(format!("{}/tests/files/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

/// Each logical stream of `name`, in the order they start, counting the codec's headers apart
/// from its audio packets.
fn streams(name: &str) -> Vec<Stream> {
    let data = file(name);
    let mut reader = OggReader::new(&data[..], Limits::default());
    let mut streams: Vec<Stream> = Vec::new();
    while let Some(p) = reader.next_packet().unwrap() {
        if p.first {
            let codec = identify(p.data);
            // FLAC's first packet says how many header packets follow it.
            let flac_headers = flac_stream_start(p.data)
                .map(|_| usize::from(u16::from_be_bytes([p.data[7], p.data[8]])));
            let headers = match codec {
                OggCodec::Vorbis => 3,
                OggCodec::Opus => 2,
                _ => 1 + flac_headers.unwrap_or(0),
            };
            streams.push(Stream {
                serial: p.serial,
                codec: Some(codec),
                headers,
                ..Stream::default()
            });
        }
        let s = streams
            .iter_mut()
            .rev()
            .find(|s| s.serial == p.serial)
            .unwrap();
        if s.headers > 0 {
            s.headers -= 1;
        } else {
            s.packets += 1;
            s.bytes += p.data.len();
        }
        s.last_granule = p.granule.or(s.last_granule);
    }
    assert_eq!((reader.skipped(), reader.dropped()), (0, 0), "{name}");
    streams
}

fn summary(s: &Stream) -> (Option<OggCodec>, usize, usize, Option<u64>) {
    (s.codec, s.packets, s.bytes, s.last_granule)
}

#[test]
fn vorbis() {
    // ffprobe: vorbis, 23 packets, 2082 bytes, duration_ts 22080
    let s = streams("vorbis.ogg");
    assert_eq!(s.len(), 1);
    assert_eq!(
        summary(&s[0]),
        (Some(OggCodec::Vorbis), 23, 2082, Some(22080))
    );
}

#[test]
fn opus() {
    // ffprobe: opus, 26 packets, 5103 bytes, duration_ts 24312
    let s = streams("opus.opus");
    assert_eq!(
        summary(&s[0]),
        (Some(OggCodec::Opus), 26, 5103, Some(24312))
    );
    // ffprobe: opus, 6 channels, 16 packets, 16522 bytes, duration_ts 14712
    let s = streams("opus-51.opus");
    assert_eq!(
        summary(&s[0]),
        (Some(OggCodec::Opus), 16, 16522, Some(14712))
    );
}

#[test]
fn flac() {
    // ffprobe: flac, 15 packets, 5161 bytes, duration_ts 14400
    let s = streams("flac.oga");
    assert_eq!(
        summary(&s[0]),
        (Some(OggCodec::Flac), 15, 5161, Some(14400))
    );
}

#[test]
fn two_streams_side_by_side() {
    // ffprobe: stream 0, 26 packets, 5103 bytes, duration_ts 24312; stream 1, 21 packets, 4435
    // bytes, duration_ts 19512
    let s = streams("two-streams.opus");
    assert_eq!(s.len(), 2);
    assert_ne!(s[0].serial, s[1].serial);
    assert_eq!(
        summary(&s[0]),
        (Some(OggCodec::Opus), 26, 5103, Some(24312))
    );
    assert_eq!(
        summary(&s[1]),
        (Some(OggCodec::Opus), 21, 4435, Some(19512))
    );
}

#[test]
fn chained_links_one_after_another() {
    // ffprobe lists the two links' packets as one stream: 37 packets, 3396 bytes, the first
    // link's 23 (2082 bytes, as vorbis.ogg) then the second's.
    let s = streams("chained.ogg");
    assert_eq!(s.len(), 2);
    assert_ne!(s[0].serial, s[1].serial);
    assert_eq!(
        summary(&s[0]),
        (Some(OggCodec::Vorbis), 23, 2082, Some(22080))
    );
    assert_eq!((s[1].packets, s[1].bytes), (37 - 23, 3396 - 2082));
    // ffprobe: duration_ts 13248, the last granule position it read, the second link's.
    assert_eq!(s[1].last_granule, Some(13248));
}

#[test]
fn the_last_granule_is_found_from_the_end() {
    let data = file("two-streams.opus");
    let s = streams("two-streams.opus");
    let end = data.len() as u64;
    let (g0, _) = last_granule(&data[..], s[0].serial, 0, end)
        .unwrap()
        .unwrap();
    let (g1, _) = last_granule(&data[..], s[1].serial, 0, end)
        .unwrap()
        .unwrap();
    assert_eq!((g0, g1), (24312, 19512));
    assert_eq!(last_granule(&data[..], 12345, 0, end).unwrap(), None);
}

#[test]
fn seeking_finds_the_page_before_a_granule() {
    let data = file("opus.opus");
    let serial = streams("opus.opus")[0].serial;
    let end = data.len() as u64;
    for target in [0, 1, 960, 5000, 12_000, 24_000, 24_312, 30_000] {
        let at = seek_granule(&data[..], serial, target, 0, end).unwrap();
        // Read on from there: every granule before the first one at or past the target is
        // below it, and the first page read has a granule below the target unless it's the
        // file's start.
        let mut reader = OggReader::new(&data[..], Limits::default());
        reader.seek(at);
        let mut granules = Vec::new();
        while let Some(p) = reader.next_packet().unwrap() {
            granules.extend(p.granule);
        }
        // Only the page found has a granule below the target, unless it's the file's start.
        let below = granules.iter().filter(|&&g| g < target).count();
        if at > 0 {
            assert!(granules[0] < target && below == 1, "{target}: {granules:?}");
        }
    }
}

#[test]
fn finds_where_a_chained_link_ends() {
    let data = file("chained.ogg");
    let first = file("vorbis.ogg").len() as u64;
    let s = streams("chained.ogg");
    let end = data.len() as u64;
    assert_eq!(link_end(&data[..], &[s[0].serial], 0, end).unwrap(), first);
    assert_eq!(
        link_end(&data[..], &[s[1].serial], first, end).unwrap(),
        end
    );
    // Within each link, the last granule.
    let in_first = last_granule(&data[..], s[0].serial, 0, first).unwrap();
    assert_eq!(in_first.map(|g| g.0), Some(22080));
}
