//! Repack three generated lossless frames into three packets. The first
//! carries part of the second and the second carries part of the third.
#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "a test stops at the first surprise"
)]
use pieria_audio::{Audio, each_block};
use pieria_core::Limits;
use pieria_dts::{LosslessBuffer, lossless_data};
use std::ops::ControlFlow;

const SOURCE: &[u8] = include_bytes!("../../pieria-dts/tests/files/xll-stereo.dtshd");

fn put(data: &mut [u8], offset: usize, width: usize, value: usize) {
    for i in 0..width {
        let j = offset + i;
        let bit = 1 << (7 - j % 8);
        data[j / 8] &= !bit;
        if value & (1 << (width - i - 1)) != 0 {
            data[j / 8] |= bit;
        }
    }
}

fn packet(data: &[u8], sync: Option<(usize, usize)>) -> Vec<u8> {
    // The single-asset stereo descriptor written by xll_writer.py.
    // Keep its channel fields, changing sizes and sync scheduling only.
    let mut header = SOURCE[..30].to_vec();
    put(&mut header, 51, 16, 29 + data.len());
    for offset in [90, 165] {
        put(&mut header, offset, 16, data.len() - 1);
    }
    put(&mut header, 181, 1, usize::from(sync.is_some()));
    if let Some((offset, delay)) = sync {
        put(&mut header, 191, 1, delay);
        put(&mut header, 192, 16, offset);
    }
    let mut crc = 0xffffu16;
    for b in &header[5..28] {
        crc ^= u16::from(*b) << 8;
        for _ in 0..8 {
            crc = (crc << 1) ^ if crc & 0x8000 != 0 { 0x1021 } else { 0 };
        }
    }
    header[28..].copy_from_slice(&crc.to_be_bytes());
    header.extend_from_slice(data);
    header
}

fn split() -> [Vec<u8>; 3] {
    let a = lossless_data(SOURCE).unwrap().unwrap();
    let b = lossless_data(&SOURCE[a.size..]).unwrap().unwrap();
    let c = lossless_data(&SOURCE[a.size + b.size..]).unwrap().unwrap();
    let (head_b, tail_b) = b.xll.split_at(2048);
    // A four-byte prefix is only a sync word, not a whole common header.
    let (head_c, tail_c) = c.xll.split_at(4);
    [
        packet(&[a.xll, head_b].concat(), Some((0, 0))),
        packet(&[tail_b, head_c].concat(), Some((tail_b.len(), 1))),
        packet(tail_c, None),
    ]
}

fn pcm(data: &[u8]) -> Vec<i32> {
    let mut out = Vec::new();
    each_block(data, None, &Limits::default(), |audio, _| {
        let Audio::Int(block) = audio else {
            panic!("unexpected core")
        };
        out.extend_from_slice(block.samples);
        Ok(ControlFlow::Continue(()))
    })
    .unwrap();
    out
}

#[test]
fn packet_boundaries_do_not_change_the_samples() {
    let bytes = split().concat();
    let expected = pcm(SOURCE);
    assert_eq!(expected.len(), 3 * 512 * 2);
    assert_eq!(pcm(&bytes), expected);
}

#[test]
fn indexed_seek_waits_for_the_scheduled_frame() {
    let [a, b, c] = split();
    let mut buffer = LosslessBuffer::default();
    assert!(buffer.push(&b).is_err());
    let mut buffer = LosslessBuffer::after_seek();
    let middle = buffer.push(&b).unwrap().unwrap();
    assert!(middle.xll.is_none());
    assert_eq!(middle.size, b.len());
    let last = buffer.push(&c).unwrap().unwrap();
    let third = lossless_data(&SOURCE[a.len() + b.len() - 4..])
        .unwrap()
        .unwrap();
    assert_eq!(last.xll, Some(third.xll));
}

#[test]
fn damage_or_a_bad_schedule_cannot_reuse_a_pending_prefix() {
    let [a, b, c] = split();
    let mut crc = b.clone();
    crc[27] ^= 1;
    for bad in [
        crc,
        packet(&b[30..], Some((b.len() - 34, 0))),
        packet(&b[30..], Some((b.len() - 35, 1))),
        packet(&vec![0; 65_000], None),
    ] {
        let mut buffer = LosslessBuffer::default();
        assert!(buffer.push(&a).is_ok());
        assert!(buffer.push(&bad).is_err());
        assert!(buffer.push(&c).is_err());
    }
}

#[test]
fn early_residuals_keep_their_order_across_a_large_backlog() {
    let a = lossless_data(SOURCE).unwrap().unwrap();
    let b = lossless_data(&SOURCE[a.size..]).unwrap().unwrap();
    let expected: Vec<_> = [a.xll, b.xll].into_iter().cycle().take(32).collect();
    let stream = expected.concat();
    // Two large packets send nearly all 32 frames. Each remaining packet
    // contributes one byte while the decoder drains one frame at a time.
    let split = 48 * 1024;
    let tail = stream.len() - 30;
    let first = packet(&stream[..split], Some((0, 0)));
    let second = packet(&stream[split..tail], None);
    let backlog = tail - a.xll.len();
    assert!(backlog > 64 * 1024 && backlog <= 96 * 1024);
    let mut buffer = LosslessBuffer::default();
    let rest = stream[tail..]
        .iter()
        .map(|byte| packet(std::slice::from_ref(byte), None));
    let packets = [first.clone(), second.clone()].into_iter().chain(rest);
    for (data, frame) in packets.zip(expected) {
        assert_eq!(buffer.push(&data).unwrap().unwrap().xll, Some(frame));
    }

    // A packet of individually valid frames can still exceed the queue.
    let mut buffer = LosslessBuffer::default();
    buffer.push(&first).unwrap();
    buffer.push(&second).unwrap();
    assert!(buffer.push(&packet(&stream[..split], None)).is_err());
    // A new sync after refusal must start with an empty queue.
    assert_eq!(buffer.push(SOURCE).unwrap().unwrap().xll, Some(a.xll));
}

#[test]
fn seeking_cannot_skip_unlimited_continuations() {
    let [_, _, c] = split();
    let mut buffer = LosslessBuffer::after_seek();
    for _ in 0..32 {
        assert!(buffer.push(&c).unwrap().unwrap().xll.is_none());
    }
    assert!(buffer.push(&c).is_err());
}

const OVER_CORE: &[u8] = include_bytes!("../../pieria-dts/tests/files/xll-core.dtshd");

/// `packet` for `template`, a DTS frame `xll_writer.py` wrote, perhaps with a core before its
/// substream: the core stays, and the descriptor's later fields sit 14 bits on (two more
/// channel flags and the coding components).
fn repacked(template: &[u8], data: &[u8], sync: Option<(usize, usize)>) -> Vec<u8> {
    let frame = pieria_headers::dts::describe(template).unwrap();
    let core = frame.core.map_or(0, |c| c.size);
    let size = frame.substream.unwrap().header_size;
    let on = if core > 0 { 14 } else { 0 };
    let mut header = template[core..core + size].to_vec();
    put(&mut header, 51, 16, size + data.len() - 1);
    for offset in [90, 165 + on] {
        put(&mut header, offset, 16, data.len() - 1);
    }
    put(&mut header, 181 + on, 1, usize::from(sync.is_some()));
    let (offset, delay) = sync.unwrap_or_default();
    put(&mut header, 191 + on, 1, delay);
    put(&mut header, 192 + on, 16, offset);
    let crc = header[5..size - 2].iter().fold(0xffffu16, |crc, b| {
        (0..8).fold(crc ^ (u16::from(*b) << 8), |c, _| {
            (c << 1) ^ if c & 0x8000 != 0 { 0x1021 } else { 0 }
        })
    });
    header[size - 2..].copy_from_slice(&crc.to_be_bytes());
    [&template[..core], &header, data].concat()
}

/// `source`'s frames `times` over, whole, and the same with half of each lossless frame sent a
/// packet early, so that no packet after the first holds one whole.
fn sent_early(source: &[u8], times: usize) -> (Vec<Vec<u8>>, Vec<Vec<u8>>) {
    let (mut whole, mut at) = (Vec::new(), 0);
    while at < source.len() {
        let size = lossless_data(&source[at..]).unwrap().unwrap().size;
        whole.push(source[at..at + size].to_vec());
        at += size;
    }
    let whole: Vec<Vec<u8>> = whole
        .iter()
        .cycle()
        .take(whole.len() * times)
        .cloned()
        .collect();
    let frames: Vec<&[u8]> = whole
        .iter()
        .map(|w| lossless_data(w).unwrap().unwrap().xll)
        .collect();
    let early = |i: usize| frames.get(i).map_or(&[][..], |f| &f[..f.len() / 2]);
    let split = (0..frames.len())
        .map(|i| {
            let due = &frames[i][if i == 0 { 0 } else { early(i).len() }..];
            let sync = match i {
                0 => Some((0, 0)),
                _ if i + 1 < frames.len() => Some((due.len(), 1)),
                _ => None,
            };
            repacked(&whole[i], &[due, early(i + 1)].concat(), sync)
        })
        .collect();
    (whole, split)
}

/// Which of `whole`'s frames `data` decodes to, by their samples, in order.
fn given(data: &[u8], whole: &[Vec<u8>]) -> Vec<Option<usize>> {
    let all = pcm(&whole.concat());
    let size = all.len() / whole.len();
    // The sources repeat, but not their cores' decode: the frame is the first from the last on.
    let mut from = 0;
    pcm(data)
        .chunks(size)
        .map(|c| {
            let found = all.chunks(size).skip(from).position(|w| w == c)?;
            from += found + 1;
            Some(from - 1)
        })
        .collect()
}

#[test]
fn residuals_sent_early_join_the_core_of_their_own_packet() {
    let (whole, split) = sent_early(OVER_CORE, 2);
    assert_eq!(whole.len(), 6);
    assert_eq!(pcm(&split.concat()), pcm(&whole.concat()));
}

#[test]
fn a_split_stream_is_picked_up_again_after_a_damaged_packet() {
    for source in [SOURCE, OVER_CORE] {
        let (whole, mut split) = sent_early(source, 5);
        // A byte of the fourth packet's substream header, under its CRC.
        let core = pieria_headers::dts::describe(&split[3]).unwrap();
        let at = core.core.map_or(0, |c| c.size) + 6;
        split[3][at] ^= 1;
        let got = given(&split.concat(), &whole);
        let want: Vec<_> = (0..3).chain(5..15).map(Some).collect();
        assert_eq!(got, want);
    }
}

#[test]
fn a_frame_whole_in_its_packet_needs_no_schedule() {
    // Each packet's one frame followed by padding, without a word of where it starts, and at
    // 96 kHz, which the buffer doesn't take: all as the single-packet reader takes them.
    let wide = include_bytes!("../../pieria-dts/tests/files/xll-96k.dtshd").as_slice();
    for (source, sync) in [(SOURCE, Some((0, 0))), (SOURCE, None), (wide, Some((0, 0)))] {
        let (whole, _) = sent_early(source, 1);
        let padded: Vec<Vec<u8>> = whole
            .iter()
            .map(|w| {
                let xll = lossless_data(w).unwrap().unwrap().xll;
                repacked(w, &[xll, &[0; 8]].concat(), sync)
            })
            .collect();
        assert_eq!(pcm(&padded.concat()), pcm(source));
        // After a seek too.
        let mut buffer = LosslessBuffer::after_seek();
        assert!(buffer.push(&padded[1]).unwrap().unwrap().xll.is_some());
    }
}

/// An EBML element: its ID, an eight-byte size, its body.
fn element(id: &[u8], body: &[u8]) -> Vec<u8> {
    let size = (body.len() as u64 | 1 << 56).to_be_bytes();
    [id, &size, body].concat()
}

/// A Matroska file of one DTS track holding `packets` by their number, 512 samples each at 48
/// kHz, in millisecond timestamps.
fn matroska(packets: &[(usize, &[u8])]) -> Vec<u8> {
    let audio = [
        element(&[0xB5], &48_000f64.to_be_bytes()),
        element(&[0x9F], &[2]),
    ]
    .concat();
    let track = [
        element(&[0xD7], &[1]),
        element(&[0x73, 0xC5], &[1]),
        element(&[0x83], &[2]),
        element(&[0x86], b"A_DTS"),
        element(&[0xE1], &audio),
    ]
    .concat();
    let mut cluster = element(&[0xE7], &[0]);
    for (number, packet) in packets {
        let [hi, lo] = ((number * 32 / 3) as i16).to_be_bytes();
        cluster.extend(element(&[0xA3], &[&[0x81, hi, lo, 0x80], *packet].concat()));
    }
    let segment = [
        element(
            &[0x15, 0x49, 0xA9, 0x66],
            &element(&[0x2A, 0xD7, 0xB1], &1_000_000u32.to_be_bytes()),
        ),
        element(&[0x16, 0x54, 0xAE, 0x6B], &element(&[0xAE], &track)),
        element(&[0x1F, 0x43, 0xB6, 0x75], &cluster),
    ]
    .concat();
    [
        element(
            &[0x1A, 0x45, 0xDF, 0xA3],
            &element(&[0x42, 0x82], b"matroska"),
        ),
        element(&[0x18, 0x53, 0x80, 0x67], &segment),
    ]
    .concat()
}

#[test]
fn a_packet_missing_from_a_container_never_joins_two_frames() {
    // Without the second packet the queued start of the second frame would run on into the end
    // of the third, whose packet announces nothing.
    let [a, b, c] = split();
    let whole = pcm(SOURCE);
    assert_eq!(pcm(&matroska(&[(0, &a), (1, &b), (2, &c)])), whole);
    assert_eq!(pcm(&matroska(&[(0, &a), (2, &c)])), whole[..1024]);
    // A longer stream is picked up again.
    let (whole, split) = sent_early(SOURCE, 5);
    let left: Vec<_> = split
        .iter()
        .enumerate()
        .filter(|(i, _)| *i != 3)
        .map(|(i, p)| (i, p.as_slice()))
        .collect();
    let want: Vec<_> = (0..3).chain(5..15).map(Some).collect();
    assert_eq!(given(&matroska(&left), &whole), want);
}
