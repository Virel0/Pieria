//! Reads any bytes as an MP4 or QuickTime file: nothing panics, and a file that reads has a
//! nonzero time scale, and tracks that each have one too.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_core::Limits;
use pieria_mp4::read;

fuzz_target!(|data: &[u8]| {
    if let Ok(movie) = read(data, &Limits::default()) {
        assert!(movie.timescale != 0);
        for track in &movie.tracks {
            assert!(track.timescale != 0);
        }
    }
});
