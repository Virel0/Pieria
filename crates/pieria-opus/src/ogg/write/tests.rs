use std::ops::ControlFlow;

use pieria_core::{Limits, Threads};
use pieria_ogg::parse_page;

use super::*;
use crate::FloatBlock;
use crate::encoder::{DELAY, PACKET_SAMPLES, Settings};
use crate::ogg::each_block;

/// The pages of `file`, in order.
fn pages(file: &[u8]) -> Vec<pieria_ogg::Page<'_>> {
    let mut out = Vec::new();
    let mut at = 0;
    while at < file.len() {
        let page = parse_page(&file[at..]).unwrap();
        at += pieria_ogg::HEADER_LEN + page.lacing.len() + page.body.len();
        out.push(page);
    }
    out
}

/// An Ogg Opus file of `len` samples of a tone in `channels` channels, and its comments.
fn file(channels: u8, len: usize, comments: &[String]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut put = |page: &[u8]| {
        out.extend_from_slice(page);
        Ok(())
    };
    let head = opus_head(channels, DELAY as u16, 44_100);
    let mut w = Writer::new(&head, &opus_tags("Pieria", comments), &mut put).unwrap();
    let settings = Settings {
        channels,
        bitrate: 64_000,
    };
    let mut enc = crate::Encoder::new(settings, &Limits::default()).unwrap();
    let c = usize::from(channels);
    let samples: Vec<f32> = (0..c * len)
        .map(|i| 0.3 * (0.05 * (i % len) as f32).sin())
        .collect();
    let block = FloatBlock {
        sample_rate: 48_000,
        channels,
        len,
        samples: &samples,
    };
    enc.push(&block, |p, _| w.packet(p, PACKET_SAMPLES as u64, &mut put))
        .unwrap();
    let summary = enc
        .finish(|p, _| w.packet(p, PACKET_SAMPLES as u64, &mut put))
        .unwrap();
    w.finish(DELAY as u64 + summary.samples, &mut put).unwrap();
    out
}

#[test]
fn pages_follow_rfc_7845() {
    let len = 48_000 * 3 + 77;
    let data = file(2, len, &["title=Tone".to_owned()]);
    let p = pages(&data);
    // The ID header alone on the first page, the comments ending the second, both at granule
    // 0; audio after, a second a page, the last page the end at the samples plus the pre-skip.
    assert!(p[0].first && !p[0].last && p[0].granule == Some(0));
    assert_eq!(p[0].lacing, [19]);
    assert_eq!(&p[0].body[..8], b"OpusHead");
    assert_eq!(p[1].granule, Some(0));
    assert_eq!(&p[1].body[..8], b"OpusTags");
    assert_eq!(p[1].lacing.len(), 1);
    let audio = &p[2..];
    assert!(audio.iter().all(|q| !q.first && !q.continued));
    let last = audio.last().unwrap();
    assert!(last.last && audio[..audio.len() - 1].iter().all(|q| !q.last));
    assert_eq!(last.granule, Some((DELAY + len) as u64));
    let mut before = 0;
    for (i, q) in audio.iter().enumerate() {
        assert_eq!(q.sequence as usize, i + 2);
        let g = q.granule.unwrap();
        assert!(
            g >= before && g - before <= 48_000 + 960,
            "page {i}: {before} to {g}"
        );
        before = g;
    }
    assert_eq!(audio.len(), 4);
}

#[test]
fn a_long_comment_header_spans_pages() {
    let lyrics = format!("lyrics={}", "la ".repeat(40_000));
    let data = file(1, 960, std::slice::from_ref(&lyrics));
    let p = pages(&data);
    // 120,035 bytes: one page of 255 lacing values of 255 bytes, then the rest, the first with
    // no packet ending on it.
    let tags = opus_tags("Pieria", &[lyrics]);
    assert_eq!(p[1].granule, None);
    assert_eq!(p[1].lacing, [255; 255]);
    assert!(p[2].continued && p[2].granule == Some(0));
    let joined: Vec<u8> = p[1..=2]
        .iter()
        .flat_map(|q| q.body.iter().copied())
        .collect();
    assert_eq!(joined, tags);
    assert!(!p[3].continued && p[3].granule.unwrap() > 0);
}

#[test]
fn decodes_to_exactly_the_samples_given() {
    for (channels, len) in [
        (1u8, 1),
        (2, 959),
        (2, 960 - DELAY),
        (1, 960 - DELAY + 1),
        (2, 48_000 + 5),
    ] {
        let data = file(channels, len, &[]);
        let mut got = 0;
        let decoded = each_block(&data[..], &Limits::default(), Threads::ONE, |b, c| {
            assert_eq!((b.channels, c.pre_skip), (channels, DELAY as u16));
            got += b.len;
            Ok(ControlFlow::Continue(()))
        })
        .unwrap();
        assert_eq!(got, len, "{channels} channels");
        assert_eq!(decoded.samples, len as u64);
    }
}
