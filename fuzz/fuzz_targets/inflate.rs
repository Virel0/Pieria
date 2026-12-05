//! Reads any bytes as a zlib stream and as a bare deflate stream, under the default limits and
//! under a 64 KiB allocation limit, so decompression bombs meet the limit: nothing panics, no
//! output is larger than its limit, a zlib stream gives what its deflate stream gives, and the
//! small limit gives the same bytes when they fit and refuses them when they don't.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_core::{Error, Limit, Limits};
use pieria_inflate::{inflate, zlib};

fuzz_target!(|data: &[u8]| {
    let small = Limits {
        max_allocation: 64 * 1024,
        ..Limits::default()
    };
    if let Ok(raw) = inflate(data, &small) {
        assert!(raw.capacity() as u64 <= small.max_allocation);
    }
    let Ok(out) = zlib(data, &Limits::default()) else {
        return;
    };
    assert!(out.capacity() as u64 <= Limits::default().max_allocation);
    assert_eq!(inflate(&data[2..], &Limits::default()).as_ref(), Ok(&out));
    match zlib(data, &small) {
        Ok(fits) => assert_eq!(fits, out),
        Err(Error::TooLarge {
            limit: Limit::Allocation,
            ..
        }) => assert!(out.len() as u64 > small.max_allocation),
        Err(e) => panic!("{e}"),
    }
});
