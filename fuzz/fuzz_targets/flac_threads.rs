//! Decodes a FLAC file on one thread and on several, and checks that both give the same blocks
//! in the same order, the same bytes skipped and MD5 check, and the same error. The file is any
//! bytes, any bytes after a valid start, or audio the encoder made from a seed in the input and
//! then damaged where the input says: changed bytes, junk put in, a stretch dropped or
//! repeated, the end cut off.

#![no_main]

use std::ops::ControlFlow;

use libfuzzer_sys::fuzz_target;
use pieria_core::audio::Block;
use pieria_core::{Error, Limits, Threads};
use pieria_flac::{
    Decoded, Encoder, STREAMINFO_AT, Settings, each_block, each_block_threaded, file_header, read,
    stream_info_block,
};

/// Block sizes from the smallest STREAMINFO allows up.
const BLOCK_SIZES: [u16; 4] = [16, 100, 576, 4096];

/// A block as the callback saw it: its sample rate, bit depth and samples.
type Seen = (u32, u8, Vec<i32>);

/// Every block of `data` as a FLAC file, and how decoding ended, on `threads` threads.
fn decode(data: &[u8], limits: &Limits, threads: usize) -> (Vec<Seen>, Result<Decoded, Error>) {
    let Ok(file) = read(data, limits) else {
        return (Vec::new(), Err(Error::Thread));
    };
    let mut seen = Vec::new();
    let mut each = |block: &Block| {
        seen.push((
            block.sample_rate,
            block.bits_per_sample,
            block.samples.to_vec(),
        ));
        Ok(if seen.len() < 2000 {
            ControlFlow::Continue(())
        } else {
            ControlFlow::Break(())
        })
    };
    let result = if threads == 1 {
        each_block(data, &file, limits, true, &mut each)
    } else {
        each_block_threaded(data, &file, limits, Threads::new(threads), true, &mut each)
    };
    (seen, result)
}

/// A FLAC file of audio made from `seed`: `length` hundred samples per channel of a tone and
/// noise, at settings `choice` picks, so even a short input makes many frames.
fn encoded(choice: u8, length: u8, seed: &[u8]) -> Vec<u8> {
    let channels = 1 + choice % 3;
    let bits = [8, 16, 24][usize::from(choice / 3 % 3)];
    let mut settings = Settings::new(44_100, channels, bits);
    settings.block_size = BLOCK_SIZES[usize::from(choice / 9 % 4)];
    settings.level = choice / 36 % 9;
    let len = usize::from(length) * 100;
    let mut state = seed
        .iter()
        .fold(0x2545_f491u32, |h, &b| h.rotate_left(5) ^ u32::from(b));
    let top = 1i32 << (bits - 3);
    let mut samples = Vec::with_capacity(len * usize::from(channels));
    for c in 0..usize::from(channels) {
        for n in 0..len {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let noise = (state >> 16) as i32 % (top / 8).max(1);
            let tone = (n as f64 * (0.02 + 0.01 * c as f64)).sin() * f64::from(top);
            samples.push(tone as i32 + noise);
        }
    }
    let mut encoder = Encoder::new(settings, &Limits::default()).unwrap();
    let mut out = file_header(&encoder.stream_info(), &[], 0).unwrap();
    let mut keep = |f: pieria_flac::Frame<'_>| {
        out.extend_from_slice(f.data);
        Ok(())
    };
    let block = Block {
        sample_rate: 44_100,
        bits_per_sample: bits,
        channels,
        len,
        samples: &samples,
    };
    encoder.push(&block, &mut keep).unwrap();
    let info = encoder.finish(&mut keep).unwrap();
    let at = STREAMINFO_AT as usize;
    out[at..at + 34].copy_from_slice(&stream_info_block(&info));
    out
}

/// `file` damaged by the operations `ops` names, four bytes each.
fn damage(mut file: Vec<u8>, ops: &[u8]) -> Vec<u8> {
    for &[op, hi, lo, value] in ops.as_chunks::<4>().0 {
        if file.is_empty() {
            break;
        }
        let at = (usize::from(hi) << 8 | usize::from(lo)) * 7 % file.len();
        let n = usize::from(value) + 1;
        match op % 5 {
            0 => file[at] ^= value | 1,
            1 => drop(file.splice(at..at, (0..n).map(|i| (i as u8).wrapping_mul(value)))),
            2 => drop(file.drain(at..(at + n).min(file.len()))),
            3 => {
                let again = file[at..(at + n * 40).min(file.len())].to_vec();
                file.splice(at..at, again);
            }
            _ => file.truncate(at.max(42)),
        }
    }
    file
}

fuzz_target!(|data: &[u8]| {
    let Some((&[mode, threads, choice, length], rest)) = data.split_first_chunk::<4>() else {
        return;
    };
    let file = match mode % 3 {
        0 => rest.to_vec(),
        1 => {
            let mut start = encoded(choice, 0, &[]);
            start.extend_from_slice(rest);
            start
        }
        // The rest of the input says how to damage the file, four bytes an operation.
        _ => damage(encoded(choice, length, rest), rest),
    };
    // Smaller than the default, so a hostile file can't slow the run down much.
    let limits = Limits {
        max_allocation: 8 << 20,
        ..Limits::default()
    };
    let one = decode(&file, &limits, 1);
    let many = decode(&file, &limits, 2 + usize::from(threads % 4));
    assert_eq!(one.1, many.1);
    assert!(one.0 == many.0, "the blocks differ");
});
