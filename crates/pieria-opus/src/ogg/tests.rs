#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test stops at the first surprise"
)]

use std::ops::ControlFlow;
use std::path::Path;

use pieria_core::{Error, Limits, Threads};
use pieria_headers::opus::OpusConfig;
use pieria_ogg::write_page;

use super::{Decoded, each_block};

/// The `OpusHead` and packets of the Matroska file `name` from `tests/files`.
fn packets(name: &str) -> (Vec<u8>, Vec<Vec<u8>>) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/files")
        .join(name);
    let data = std::fs::read(path).unwrap();
    let limits = Limits::default();
    let mkv = pieria_mkv::read(&data[..], &limits).unwrap();
    let track = &mkv.tracks[0];
    let mut out = Vec::new();
    pieria_mkv::each_frame(&data[..], &mkv, &[track.number], None, &limits, |f| {
        out.push(f.data);
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    (track.codec_private.clone(), out)
}

/// An Ogg stream of serial `serial`: its header and tags pages, then a page for each run of
/// `packets` with its granule position, the last flagged as the stream's last if `ends`.
fn stream(serial: u32, head: &[u8], pages: &[(&[Vec<u8>], u64)], ends: bool) -> Vec<u8> {
    let page = |flags, granule, sequence, packets: &[&[u8]]| {
        let mut lacing = Vec::new();
        for p in packets {
            lacing.extend(std::iter::repeat_n(255, p.len() / 255));
            lacing.push((p.len() % 255) as u8);
        }
        write_page(flags, granule, serial, sequence, &lacing, &packets.concat())
    };
    let mut out = page(2, Some(0), 0, &[head]);
    out.extend(page(0, Some(0), 1, &[b"OpusTags\0\0\0\0\0\0\0\0"]));
    for (i, (packets, granule)) in pages.iter().enumerate() {
        let flags = if ends && i + 1 == pages.len() { 4 } else { 0 };
        let packets: Vec<&[u8]> = packets.iter().map(Vec::as_slice).collect();
        out.extend(page(flags, Some(*granule), i as u32 + 2, &packets));
    }
    out
}

/// Each channel of what `each_block` hands out from `data` on `threads` threads, the header of
/// the last block, and what it says it did.
fn decode(data: &[u8], threads: usize) -> (Vec<Vec<f32>>, Option<OpusConfig>, Decoded) {
    let mut channels: Vec<Vec<f32>> = Vec::new();
    let mut header = None;
    let done = each_block(
        data,
        &Limits::default(),
        Threads::new(threads),
        |b, config| {
            channels.resize(usize::from(b.channels), Vec::new());
            for (c, out) in channels.iter_mut().enumerate() {
                out.extend_from_slice(b.channel(c).unwrap());
            }
            header = Some(config.clone());
            Ok(ControlFlow::Continue(()))
        },
    )
    .unwrap();
    (channels, header, done)
}

/// The test file's 11 packets of 960 samples as an Ogg stream of three pages, of 4, 4 and 3
/// packets, ending at granule position `end`.
fn three_pages(end: u64) -> Vec<u8> {
    let (head, p) = packets("celt-stereo.mkv");
    stream(
        7,
        &head,
        &[(&p[..4], 3840), (&p[4..8], 7680), (&p[8..], end)],
        true,
    )
}

#[test]
fn drops_the_pre_skip_and_ends_at_the_last_granule_position() {
    // The header's pre-skip is 120 samples (the low-delay application's).
    let (channels, header, done) = decode(&three_pages(10_000), 1);
    assert_eq!(header.unwrap().pre_skip, 120);
    assert_eq!(done.samples, 10_000 - 120);
    assert_eq!(channels[1].len(), 10_000 - 120);
    assert_eq!((done.links, done.refused, done.skipped), (1, 0, 0));
    // The audio is the decoder's, its first 120 samples dropped.
    let (head, p) = packets("celt-stereo.mkv");
    let mut decoder =
        crate::StreamDecoder::new(&pieria_headers::opus::parse_opus_head(&head).unwrap()).unwrap();
    let mut right = Vec::new();
    for packet in &p {
        right.extend_from_slice(decoder.decode(packet).unwrap().channel(1).unwrap());
    }
    assert_eq!(channels[1], right[..10_000 - 120]);
}

#[test]
fn cuts_only_the_last_page_counted_from_the_page_before() {
    // A last granule position before the page's start drops the page, nothing before it; one
    // past its samples keeps them all.
    assert_eq!(decode(&three_pages(7_000), 1).2.samples, 7680 - 120);
    assert_eq!(decode(&three_pages(20_000), 1).2.samples, 10_560 - 120);
    // The page before's granule position, not the samples decoded, is where the last starts.
    let (head, p) = packets("celt-stereo.mkv");
    let moved = stream(
        7,
        &head,
        &[(&p[..4], 3840), (&p[4..8], 9000), (&p[8..], 10_000)],
        true,
    );
    assert_eq!(decode(&moved, 1).2.samples, 7680 + 1000 - 120);
    // The first audio page's granule position changes nothing.
    let first = stream(
        7,
        &head,
        &[(&p[..4], 1000), (&p[4..8], 7680), (&p[8..], 10_000)],
        true,
    );
    assert_eq!(decode(&first, 1).2.samples, 10_000 - 120);
    // One page that is also the last counts from the start.
    let one = stream(7, &head, &[(&p[..], 9000)], true);
    assert_eq!(decode(&one, 1).2.samples, 9000 - 120);
    // A stream that ends without its last page keeps everything.
    let open = stream(
        7,
        &head,
        &[(&p[..4], 3840), (&p[4..8], 7680), (&p[8..], 10_000)],
        false,
    );
    assert_eq!(decode(&open, 1).2.samples, 10_560 - 120);
}

#[test]
fn decodes_chained_links_each_with_its_own_pre_skip() {
    let mut chained = three_pages(10_000);
    let (head, p) = packets("celt-5.1.mkv");
    chained.extend(stream(9, &head, &[(&p[..], 9000)], true));
    let mut headers = Vec::new();
    let done = each_block(&chained[..], &Limits::default(), Threads::ONE, |_, c| {
        headers.push(c.channels);
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    assert_eq!(done.links, 2);
    let pre_skip = usize::from(
        pieria_headers::opus::parse_opus_head(&head)
            .unwrap()
            .pre_skip,
    );
    assert_eq!(done.samples, (10_000 - 120 + 9000 - pre_skip) as u64);
    assert_eq!(headers.first(), Some(&2));
    assert_eq!(headers.last(), Some(&6));
}

#[test]
fn every_thread_count_gives_the_same_audio() {
    let (head, p) = packets("celt-5.1.mkv");
    let pages: Vec<(&[Vec<u8>], u64)> = vec![(&p[..5], 4800), (&p[5..], 10_000)];
    let mut data = stream(3, &head, &pages, true);
    // A damaged packet, refused alike.
    let broken = stream(4, &head, &[(&[vec![0xFF, 0xFF]][..], 960)], true);
    data.extend(broken);
    let one = decode(&data, 1);
    assert_eq!(one.2.refused, 1);
    for threads in [2, 3, 4, 8] {
        let many = decode(&data, threads);
        assert_eq!(one.0, many.0, "{threads} threads");
        assert_eq!(one.2, many.2, "{threads} threads");
    }
}

#[test]
fn stops_when_asked_and_refuses_ambisonics() {
    let data = three_pages(10_000);
    let mut blocks = 0;
    let done = each_block(&data[..], &Limits::default(), Threads::new(2), |_, _| {
        blocks += 1;
        Ok(ControlFlow::Break(()))
    })
    .unwrap();
    assert_eq!((blocks, done.samples), (1, 3840 - 120));
    // The 5.1 header's family made 2, ambisonics.
    let (mut head, p) = packets("celt-5.1.mkv");
    head[18] = 2;
    let refused = each_block(
        &stream(3, &head, &[(&p[..], 9000)], true)[..],
        &Limits::default(),
        Threads::ONE,
        |_, _| Ok(ControlFlow::Continue(())),
    );
    assert!(
        matches!(refused, Err(Error::Unsupported { .. })),
        "{refused:?}"
    );
}
