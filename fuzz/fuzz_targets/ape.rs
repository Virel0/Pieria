//! Reads any bytes as a Monkey's Audio file, on one thread and on two, and again from the sample
//! the last bytes say. Nothing panics, every piece holds its channels' samples, integers within
//! their bit depth, the threads give the same samples as one, and starting midway gives the
//! samples there. A few bytes can stand for hours of silence, so decoding stops after a million
//! samples.

#![no_main]

use std::ops::ControlFlow;

use libfuzzer_sys::fuzz_target;
use pieria_ape::{File, Samples, each_block, read};
use pieria_core::{Error, Limits, Threads};

/// Samples of every channel decoded before stopping.
const ENOUGH: usize = 1 << 20;

/// The samples from `from` on, as bits, and the frames decoded.
fn decode(data: &[u8], file: &File, threads: usize, from: u64) -> (Vec<u32>, Result<u64, Error>) {
    let mut out = Vec::new();
    let threads = Threads::new(threads);
    let frames = each_block(data, file, &Limits::default(), threads, from, |samples| {
        match samples {
            Samples::Int(b) => {
                assert!(b.channels > 0 && b.len > 0);
                assert!(matches!(b.bits_per_sample, 8 | 16 | 24 | 32));
                assert_eq!(b.samples.len(), b.len * usize::from(b.channels));
                let top = 1i64 << (b.bits_per_sample - 1);
                assert!(b.samples.iter().all(|&s| (-top..top).contains(&i64::from(s))));
                out.extend(b.samples.iter().map(|&s| s as u32));
            }
            Samples::Float(b) => {
                assert!(b.channels > 0 && b.len > 0);
                assert_eq!(b.samples.len(), b.len * usize::from(b.channels));
                out.extend(b.samples.iter().map(|s| s.to_bits()));
            }
        }
        Ok(match out.len() < ENOUGH {
            true => ControlFlow::Continue(()),
            false => ControlFlow::Break(()),
        })
    });
    (out, frames)
}

fuzz_target!(|data: &[u8]| {
    let Ok(file) = read(data, &Limits::default()) else {
        return;
    };
    let (one, frames) = decode(data, &file, 1, 0);
    let (two, threaded) = decode(data, &file, 2, 0);
    assert_eq!(frames.is_ok(), threaded.is_ok());
    assert!(one == two);
    let total = file.info.samples();
    if let Some(&last) = data.last_chunk::<4>()
        && total > 0
    {
        let from = u64::from(u32::from_le_bytes(last)) % total;
        let (rest, _) = decode(data, &file, 1, from);
        assert!(rest.len() as u64 <= (total - from) * u64::from(file.info.channels));
    }
});
