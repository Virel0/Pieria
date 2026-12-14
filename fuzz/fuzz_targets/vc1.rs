//! Reads any bytes as VC-1's headers: a byte stream's sequence header and entry point, each
//! header on its own (the entry point after the first sequence header found), `STRUCT_C` and
//! annex L's sequence layer. Nothing panics, and what reads stays within the ranges SMPTE ST
//! 421:2013 gives its fields: coded sizes of 2 to 8192, an entry point no larger than its
//! sequence, display sizes of 1 to 16384, and aspect ratios and frame rates with no zero term.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_headers::vc1;

fuzz_target!(|data: &[u8]| {
    let _ = vc1::starts_keyframe(data);
    if let Ok(Some(s)) = vc1::find_stream(data) {
        check(&s.sequence);
        if let Some(e) = s.entry_point {
            check_entry(&e, &s.sequence);
        }
    }
    if let Ok(s) = vc1::parse_sequence_header(data) {
        check(&s);
        if let Ok(e) = vc1::parse_entry_point(data, &s) {
            check_entry(&e, &s);
        }
    }
    if let Ok(c) = vc1::parse_struct_c(data) {
        if let vc1::StructC::SimpleMain(m) = c {
            assert_ne!(m.profile, vc1::Profile::Advanced);
        }
        let _ = c.profile().name();
    }
    if let Ok(l) = vc1::parse_sequence_layer(data) {
        assert!(l.width <= 8192 && l.height <= 8192 && l.level <= 7);
    }
});

fn check(s: &vc1::Sequence) {
    assert!((2..=8192).contains(&s.max_coded_width) && (2..=8192).contains(&s.max_coded_height));
    if let Some((w, h)) = s.display_size {
        assert!((1..=16384).contains(&w) && (1..=16384).contains(&h));
    }
    if let Some((w, h)) = s.sample_aspect_ratio {
        assert!(w > 0 && h > 0);
    }
    if let Some((n, d)) = s.frame_rate {
        assert!(n > 0 && d > 0);
    }
    assert!(s.hrd_buckets.is_none_or(|n| n < 32));
}

fn check_entry(e: &vc1::EntryPoint, s: &vc1::Sequence) {
    if let Some((w, h)) = e.coded_size {
        assert!(w >= 2 && w <= s.max_coded_width && h >= 2 && h <= s.max_coded_height);
    }
    assert!(e.extended_mv || !e.extended_dmv);
}
