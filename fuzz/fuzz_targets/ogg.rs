//! Reads any bytes as an Ogg file: every packet of every stream, then a seek by granule position,
//! the last granule and where the first link ends. Nothing panics, packets lie within the data,
//! and every offset found lies within the range searched.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_core::Limits;
use pieria_ogg::{OggReader, identify, last_granule, link_end, parse_page, seek_granule};

fuzz_target!(|data: &[u8]| {
    // Smaller than the default, so a hostile packet can't slow the run down much.
    let limits = Limits {
        max_allocation: 1 << 20,
        max_elements: 64,
        ..Limits::default()
    };
    let _ = parse_page(data);
    let len = data.len() as u64;
    let mut reader = OggReader::new(data, limits);
    let mut serials = Vec::new();
    let mut packets = 0u32;
    while let Ok(Some(p)) = reader.next_packet() {
        assert!(p.data.len() as u64 <= len && p.page_at < len);
        if p.first {
            let _ = identify(p.data);
            serials.push(p.serial);
        }
        packets += 1;
        if packets > 10_000 {
            break;
        }
    }
    assert!(reader.skipped() <= len);
    let Some(&serial) = serials.first() else {
        return;
    };
    let target = data.get(..8).map_or(0, |b| {
        u64::from_le_bytes(b.try_into().unwrap_or_default()) % 100_000
    });
    if let Ok(at) = seek_granule(data, serial, target, 0, len) {
        assert!(at <= len);
        reader.seek(at);
        let _ = reader.next_packet();
    }
    if let Ok(Some((_, at))) = last_granule(data, serial, 0, len) {
        assert!(at < len);
    }
    if let Ok(end) = link_end(data, &serials, 0, len) {
        assert!(end <= len);
    }
});
