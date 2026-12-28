use super::*;

fn packets(count: usize) -> Vec<u8> {
    let mut out = Vec::new();
    for _ in 0..count {
        out.push(0x47);
        out.extend([0xFF; 187]);
    }
    out
}

#[test]
fn a_start_needs_more_than_one_sync_byte() {
    assert!(starts(&packets(8)));
    assert!(!starts(&packets(7)));
    assert!(!starts(&[0x47; 100]));
    assert!(!starts(b"RIFF\0\0\0\0junk"));
    assert!(starts(b"RIFF\0\0\0\0AVI "));
    assert!(!starts(b"\xFF\xFB\x90\x00 one header alone"));
}

#[test]
fn many_false_starts_are_given_up_on() {
    let bait = b"OggS".repeat(100_000);
    let found = media(&bait, 400_000, Depth::Everything, &Limits::default()).unwrap();
    assert_eq!(found, None);
}
