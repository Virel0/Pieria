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
fn seeking_cannot_skip_unlimited_continuations() {
    let [_, _, c] = split();
    let mut buffer = LosslessBuffer::after_seek();
    for _ in 0..32 {
        assert!(buffer.push(&c).unwrap().unwrap().xll.is_none());
    }
    assert!(buffer.push(&c).is_err());
}
