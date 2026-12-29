#![allow(clippy::unwrap_used, reason = "a test stops at the first surprise")]

use super::*;
use crate::testing::{file, object as object_of, packet, video};

fn index(interval: u64, count: u32, packets: &[u32]) -> Vec<u8> {
    let mut b = vec![0; 16];
    b.extend(interval.to_le_bytes());
    b.extend(1u32.to_le_bytes());
    b.extend(count.to_le_bytes());
    for p in packets {
        b.extend(p.to_le_bytes());
        b.extend(1u16.to_le_bytes());
    }
    object_of(INDEX, &b)
}

fn read(after: &[u8], limits: &Limits) -> Result<Option<Index>, Error> {
    let packets = [packet(&[(0x81, 0, 0, 1, 0, b"a")])];
    let bytes = [&file(&[video(1, *b"WMV2", &[])], &packets), after].concat();
    let asf = crate::read(bytes.as_slice(), limits).unwrap();
    read_index(bytes.as_slice(), &asf, limits)
}

#[test]
fn an_entry_a_second_from_before_the_preroll() {
    let found = read(
        &index(10_000_000, 6, &[0, 0, 0, 0, 5, 9]),
        &Limits::default(),
    );
    let found = found.unwrap().unwrap();
    // The file starts 3.1 s in: its first 0.9 s are the fourth entry's.
    assert_eq!(found.packet_before(0), 0);
    assert_eq!(found.packet_before(899), 0);
    assert_eq!(found.packet_before(900), 5);
    assert_eq!(found.packet_before(1900), 9);
    // Past the last entry, its packet.
    assert_eq!(found.packet_before(u64::MAX), 9);
    // Another object before it is passed over.
    let bytes = [object_of([7; 16], &[0; 40]), index(10_000_000, 1, &[3])].concat();
    let after = read(&bytes, &Limits::default()).unwrap().unwrap();
    assert_eq!(after.packet_before(0), 3);
}

#[test]
fn a_file_without_an_index_has_none() {
    let limits = Limits::default();
    assert_eq!(read(&[], &limits), Ok(None));
    assert_eq!(read(&object_of([7; 16], &[0; 40]), &limits), Ok(None));
    assert_eq!(read(&index(0, 1, &[0]), &limits), Ok(None));
    assert_eq!(read(&index(1, 0, &[]), &limits), Ok(None));
}

#[test]
fn an_index_with_more_entries_than_it_holds_is_refused() {
    let limits = Limits::default();
    let bytes = index(10_000_000, 3, &[0]);
    assert!(matches!(
        read(&bytes, &limits),
        Err(Error::Truncated { .. })
    ));
    let bytes = index(10_000_000, u32::MAX, &[0]);
    assert!(matches!(read(&bytes, &limits), Err(Error::TooLarge { .. })));
}
