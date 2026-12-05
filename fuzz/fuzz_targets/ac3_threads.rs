//! Decodes an AC-3 or E-AC-3 stream on one thread and on several, walking it as a raw stream
//! (on by what a frame took, or after an error to the next sync word), and checks that every
//! call gives the same frame, bit for bit, or the same error. The stream is test files joined
//! in an order the input picks, then changed where the input says, each changed frame's CRCs
//! made right again so it reaches the audio blocks and may fail partway through them.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_ac3::{Decoder, Frame, Options, decode_threaded, frame_len};
use pieria_core::{Error, Threads};
use pieria_headers::ac3::{SyncFrame, parse_syncframe};

const FILES: [&[u8]; 6] = [
    include_bytes!("../../crates/pieria-ac3/tests/files/5.1.ac3"),
    include_bytes!("../../crates/pieria-ac3/tests/files/stereo.ac3"),
    include_bytes!("../../crates/pieria-ac3/tests/files/short-5.1.ac3"),
    include_bytes!("../../crates/pieria-ac3/tests/files/crafted-7.1.eac3"),
    include_bytes!("../../crates/pieria-ac3/tests/files/crafted-aht.eac3"),
    include_bytes!("../../crates/pieria-ac3/tests/files/crafted-2-blocks.eac3"),
];

type Call = Result<(Vec<u32>, usize), Error>;

fn seen(result: Result<(Frame<'_>, usize), Error>) -> Call {
    result.map(|(frame, len)| {
        let bits = frame.audio.samples.iter().map(|s| s.to_bits()).collect();
        (bits, len)
    })
}

/// Every call of a walk of `data`, `step` decoding at each place.
fn walk(data: &[u8], mut step: impl FnMut(u64, &[u8]) -> Call) -> Vec<Call> {
    let mut calls = Vec::new();
    let mut at = 0;
    while at + 1 < data.len() && calls.len() < 400 {
        let call = step(at as u64, &data[at..]);
        match &call {
            Ok((_, len)) => at += len,
            Err(_) => {
                at += 1;
                while at + 1 < data.len() && data[at..at + 2] != [0x0b, 0x77] {
                    at += 1;
                }
            }
        }
        calls.push(call);
    }
    calls
}

/// The CRC of ETSI TS 102 366, 6.10.1.
fn crc16(data: &[u8]) -> u16 {
    let mut crc = 0u16;
    for &byte in data {
        crc ^= u16::from(byte) << 8;
        for _ in 0..8 {
            crc = if crc & 0x8000 != 0 {
                (crc << 1) ^ 0x8005
            } else {
                crc << 1
            };
        }
    }
    crc
}

/// Makes the CRCs of the frame at the start of `frame` right: AC-3's `crc1`, found by solving
/// the CRC's linear equations over GF(2), and its `crc2`, or E-AC-3's one CRC.
fn fix_crcs(frame: &mut [u8], ac3: bool) {
    let size = frame.len();
    if !ac3 {
        let crc = crc16(&frame[2..size - 2]);
        frame[size - 2..].copy_from_slice(&crc.to_be_bytes());
        return;
    }
    let split = 2 * (((size / 2) >> 1) + ((size / 2) >> 3));
    let crc2 = crc16(&frame[split..size - 2]);
    frame[size - 2..].copy_from_slice(&crc2.to_be_bytes());
    frame[2..4].fill(0);
    let mut want = crc16(&frame[2..split]);
    let mut probe = vec![0u8; split - 2];
    let mut rows: Vec<(u16, u16)> = (0..16)
        .map(|i| {
            probe[..2].copy_from_slice(&(1u16 << i).to_be_bytes());
            (crc16(&probe), 1u16 << i)
        })
        .collect();
    let mut solution = 0u16;
    for b in (0..16).rev() {
        let Some(p) = rows.iter().position(|&(e, _)| e >> b & 1 == 1) else {
            continue;
        };
        let pivot = rows.remove(p);
        for row in &mut rows {
            if row.0 >> b & 1 == 1 {
                *row = (row.0 ^ pivot.0, row.1 ^ pivot.1);
            }
        }
        if want >> b & 1 == 1 {
            want ^= pivot.0;
            solution ^= pivot.1;
        }
    }
    frame[2..4].copy_from_slice(&solution.to_be_bytes());
}

/// Changes the byte `at` of `stream` to `value`, and makes the CRCs of the frame it falls in
/// right again where the bytes before it are a frame.
fn change(stream: &mut [u8], at: usize, value: u8, mut frame_at: usize) {
    stream[at] = value;
    while let Ok(header) = parse_syncframe(&stream[frame_at..]) {
        let (size, ac3) = match header {
            SyncFrame::Ac3(h) => (h.size, true),
            SyncFrame::Eac3(h) => (h.size, false),
        };
        if size < 6 || frame_at + size > stream.len() {
            return;
        }
        if at < frame_at + size {
            fix_crcs(&mut stream[frame_at..frame_at + size], ac3);
            return;
        }
        frame_at += size;
    }
}

fuzz_target!(|data: &[u8]| {
    let Some((&[order, threads, options], changes)) = data.split_first_chunk::<3>() else {
        return;
    };
    let mut stream = Vec::new();
    for i in 0..4 {
        stream.extend_from_slice(FILES[usize::from(order >> (2 * i)) % FILES.len()]);
    }
    for &[hi, lo, value] in changes.as_chunks::<3>().0.iter().take(16) {
        let at = (usize::from(hi) << 8 | usize::from(lo)) * 3 % stream.len();
        change(&mut stream, at, value, 0);
    }
    let options = Options {
        dynamic_range: f32::from(options % 4) / 2.0,
        heavy_compression: options & 4 != 0,
        dither: options & 8 != 0,
    };
    let mut decoder = Decoder::new(options);
    let one = walk(&stream, |_, rest| seen(decoder.decode(rest)));
    let read = |send: &mut dyn FnMut(u64, Vec<u8>) -> bool| {
        let mut at = 0;
        while at + 1 < stream.len() {
            match frame_len(&stream[at..]) {
                Ok(len) if !send(at as u64, stream[at..at + len].to_vec()) => break,
                Ok(len) => at += len,
                Err(_) => at += 1,
            }
        }
        Ok(())
    };
    let many = decode_threaded(
        Threads::new(2 + usize::from(threads % 4)),
        options,
        read,
        |t| walk(&stream, |place, rest| seen(t.decode(place, rest))),
    )
    .unwrap();
    assert_eq!(one.len(), many.len());
    for (a, b) in one.iter().zip(&many) {
        assert!(a == b, "a call differs");
    }
});
