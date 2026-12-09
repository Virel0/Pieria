//! Reads any bytes as two inputs of raw frames, in a format, size and window the first bytes
//! choose, and scores one against the other with `pieria-quality` on one thread and on
//! several: nothing panics, both give the same scores or the same error, and every score is
//! within SSIM's range of −1 to 1.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_core::{Limits, Threads};
use pieria_quality::{Format, Layout, Window, compare};

const FORMATS: [Format; 4] = [Format::Yuv420p, Format::Yuv420p10le, Format::Nv12, Format::P010];

fuzz_target!(|data: &[u8]| {
    let Some((&[choice, width, height], rest)) = data.split_first_chunk::<3>() else {
        return;
    };
    let format = FORMATS[usize::from(choice % 4)];
    let window = if choice & 4 == 0 {
        Window::Gaussian
    } else {
        Window::Blocks
    };
    let limits = Limits {
        max_allocation: 1 << 20,
        ..Limits::default()
    };
    let (w, h) = (u32::from(width % 48) + 1, u32::from(height % 48) + 1);
    let Ok(layout) = Layout::new(format, w, h, &limits) else {
        return;
    };
    // Mostly inputs of the same length; now and then of lengths one byte apart.
    let half = rest.len() / 2;
    let (a, b) = if choice & 8 == 0 {
        (&rest[..half], &rest[half..2 * half])
    } else {
        rest.split_at(half)
    };
    let one = compare(a, b, &layout, window, &limits, Threads::ONE);
    let threads = Threads::new(2 + usize::from(choice >> 4) % 3);
    assert_eq!(compare(a, b, &layout, window, &limits, threads), one);
    if let Ok(summary) = one {
        for s in summary.frames.iter().chain([&summary.mean]) {
            for score in [s.y, s.u, s.v, s.all] {
                assert!((-1.0 - 1e-9..=1.0 + 1e-9).contains(&score), "{score}");
            }
        }
    }
});
