use pieria_core::{Error, Limit, Limits};

use crate::inflate as run;
use crate::testing::Writer;

fn inflate(data: &[u8]) -> Result<Vec<u8>, Error> {
    run(data, &Limits::default())
}

fn what(data: &[u8]) -> &'static str {
    match inflate(data) {
        Err(Error::Invalid { what, .. }) => what,
        other => panic!("{other:?}"),
    }
}

/// A block's three header bits.
fn header(last: bool, kind: u32) -> Writer {
    Writer::default().field(u32::from(last), 1).field(kind, 2)
}

/// Fixed codes (RFC 1951, section 3.2.6): a literal or length symbol.
fn fixed(w: Writer, symbol: u32) -> Writer {
    match symbol {
        0..=143 => w.code(0x30 + symbol, 8),
        144..=255 => w.code(0x190 + symbol - 144, 9),
        256..=279 => w.code(symbol - 256, 7),
        _ => w.code(0xC0 + symbol - 280, 8),
    }
}

#[test]
fn reads_stored_blocks() {
    let data = header(false, 0)
        .bytes(&[2, 0, 0xFD, 0xFF, b'h', b'i'])
        .field(1, 1)
        .field(0, 2)
        .bytes(&[1, 0, 0xFE, 0xFF, b'!'])
        .finish();
    assert_eq!(inflate(&data).unwrap(), b"hi!");
    let empty = header(true, 0).bytes(&[0, 0, 0xFF, 0xFF]).finish();
    assert_eq!(inflate(&empty).unwrap(), b"");
}

#[test]
fn reads_a_fixed_code_block_with_matches_and_extra_bits() {
    let mut w = header(true, 1);
    for &c in b"abcdef" {
        w = fixed(w, u32::from(c));
    }
    // Length 12: code 265 (11, one extra bit 1). Distance 6: code 4 (5, one extra bit 1).
    w = fixed(w, 265).field(1, 1).code(4, 5).field(1, 1);
    // Length 5: code 259. Distance 1: code 0, overlapping what it writes.
    w = fixed(w, u32::from(b'z'));
    w = fixed(w, 259).code(0, 5);
    // Length 258: code 285, no extra bits.
    w = fixed(w, 285).code(0, 5);
    let data = fixed(w, 256).finish();
    let want = [&b"abcdefabcdefabcdef"[..], &[b'z'; 264]].concat();
    assert_eq!(inflate(&data).unwrap(), want);
}

/// A dynamic block's header whose code-length code gives each of 0 to 15 four bits, so a
/// length is written as itself; then `lengths` for `literals` literal/length codes and the
/// distance codes after them.
fn dynamic(last: bool, literals: u32, lengths: &[u32]) -> Writer {
    let distances = lengths.len() as u32 - literals;
    let mut w = header(last, 2)
        .field(literals - 257, 5)
        .field(distances - 1, 5)
        .field(19 - 4, 4);
    // In the order 16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15.
    for symbol in [
        16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
    ] {
        w = w.field(if symbol < 16 { 4 } else { 0 }, 3);
    }
    for &len in lengths {
        w = w.code(len, 4);
    }
    w
}

/// Lengths for 258 literal/length codes: 'a', 'b', end of block and length 3 two bits each;
/// then `distances`.
fn ab_lengths(distances: &[u32]) -> Vec<u32> {
    let mut lengths = vec![0; 258];
    for s in [97, 98, 256, 257] {
        lengths[s] = 2;
    }
    lengths.extend_from_slice(distances);
    lengths
}

#[test]
fn reads_a_dynamic_block_with_a_lone_distance_code() {
    // a 00, b 01, end 10, length 3 11; distance code 1 (2) alone, as 0.
    let data = dynamic(true, 258, &ab_lengths(&[0, 1]))
        .code(0b00, 2)
        .code(0b01, 2)
        .code(0b11, 2)
        .code(0, 1)
        .code(0b10, 2)
        .finish();
    assert_eq!(inflate(&data).unwrap(), b"ababa");
}

#[test]
fn reads_a_dynamic_block_whose_lengths_use_the_repeat_codes() {
    // The code-length code: 0, 2, 17 and 18 two bits each: 00, 01, 10, 11. Given for the
    // first 16 symbols of the order (16, 17, 18, 0, ..., 2).
    let mut w = header(true, 2).field(1, 5).field(4, 5).field(16 - 4, 4);
    for symbol in [16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2] {
        w = w.field(
            if [0, 2, 17, 18].contains(&symbol) {
                2
            } else {
                0
            },
            3,
        );
    }
    let (zero, two, run, long) = (0b00, 0b01, 0b10, 0b11);
    w = w.code(long, 2).field(97 - 11, 7); // 0 to 96
    w = w.code(two, 2).code(two, 2); // a, b
    w = w.code(long, 2).field(138 - 11, 7); // 99 to 236
    w = w.code(long, 2).field(0, 7); // 237 to 247
    w = w.code(run, 2).field(8 - 3, 3); // 248 to 255
    w = w.code(two, 2).code(two, 2); // end, length 3
    // Distances 0 to 4: 0, then 2 four times, the last three as a repeat of the one before.
    w = w.code(zero, 2).code(two, 2);
    // No code 16 in this code-length code, so repeat by hand.
    w = w.code(two, 2).code(two, 2).code(two, 2);
    // Distance code 1 is the first two-bit distance code: 00.
    let data = w
        .code(0b00, 2)
        .code(0b01, 2)
        .code(0b11, 2)
        .code(0b00, 2)
        .code(0b10, 2)
        .finish();
    assert_eq!(inflate(&data).unwrap(), b"ababa");
}

#[test]
fn refuses_reserved_blocks_and_codes_deflate_doesnt_define() {
    assert_eq!(what(&[0x07]), "a deflate block of the reserved type");
    let bad = header(true, 0).bytes(&[1, 0, 0xFF, 0xFF, b'x']).finish();
    assert_eq!(
        what(&bad),
        "a stored block whose length and its complement differ"
    );
    let length = fixed(fixed(header(true, 1), 97), 286).finish();
    assert_eq!(what(&length), "a length code deflate doesn't define");
    let distance = fixed(fixed(header(true, 1), 97), 257).code(30, 5).finish();
    assert_eq!(what(&distance), "a distance code deflate doesn't define");
}

#[test]
fn refuses_a_distance_back_past_the_start() {
    let first = fixed(header(true, 1), 257).code(0, 5);
    assert_eq!(
        what(&fixed(first, 256).finish()),
        "a distance back past the start of the data"
    );
    // Distance 2 after one byte.
    let one = fixed(fixed(header(true, 1), 97), 257).code(1, 5);
    assert_eq!(
        what(&fixed(one, 256).finish()),
        "a distance back past the start of the data"
    );
}

#[test]
fn refuses_bad_dynamic_headers() {
    // 287 literal/length codes.
    let many = header(true, 2).field(30, 5).field(0, 5).field(0, 4);
    assert_eq!(what(&many.finish()), "more than 286 literal/length codes");
    // A code-length code of 16, 17, 18 and 0, each one bit.
    let mut over = header(true, 2).field(0, 5).field(0, 5).field(0, 4);
    for _ in 0..4 {
        over = over.field(1, 3);
    }
    assert_eq!(what(&over.finish()), "an oversubscribed Huffman code");
    // 16 one bit, 0 two bits: half a pattern unused.
    let mut incomplete = header(true, 2).field(0, 5).field(0, 5).field(0, 4);
    for len in [1, 0, 0, 2] {
        incomplete = incomplete.field(len, 3);
    }
    assert_eq!(what(&incomplete.finish()), "an incomplete Huffman code");
    // Literal/length lengths that oversubscribe, or leave codes unused.
    let mut lengths = vec![0; 258];
    lengths[97] = 1;
    lengths[98] = 1;
    lengths[256] = 1;
    lengths.push(1);
    let data = dynamic(true, 258, &lengths).finish();
    assert_eq!(what(&data), "an oversubscribed Huffman code");
    lengths[98] = 0;
    lengths[97] = 2;
    lengths[256] = 2;
    let data = dynamic(true, 258, &lengths).finish();
    assert_eq!(what(&data), "an incomplete Huffman code");
}

/// A dynamic block's header whose code-length code is `first` (code 0) and 0 (code 1), for
/// 257 literal/length codes and one distance code.
fn two_symbols(first: u32) -> Writer {
    // The lengths in the order 16, 17, 18, 0.
    let mut w = header(true, 2).field(0, 5).field(0, 5).field(0, 4);
    for symbol in [16, 17, 18, 0] {
        w = w.field(u32::from(symbol == first || symbol == 0), 3);
    }
    w
}

#[test]
fn refuses_code_lengths_that_repeat_nothing_or_run_past_the_end() {
    // Code 16 first: 16 is code 0, 0 code 1 (canonical order by symbol puts 0 first: 0 is 0).
    // With 0 and 16 both one bit, 0 is code 0 and 16 code 1.
    let data = two_symbols(16).code(1, 1).field(0, 2).finish();
    assert_eq!(what(&data), "a repeated code length with none before it");
    // 138 zeros and 138 more, past the 258 lengths.
    let data = two_symbols(18)
        .code(1, 1)
        .field(127, 7)
        .code(1, 1)
        .field(127, 7)
        .finish();
    assert_eq!(what(&data), "code lengths repeated past the last code");
    // 258 zeros: no end-of-block code.
    let data = two_symbols(18)
        .code(1, 1)
        .field(127, 7)
        .code(1, 1)
        .field(120 - 11, 7)
        .finish();
    assert_eq!(what(&data), "a deflate block without an end-of-block code");
}

#[test]
fn says_the_data_ended_for_every_cut_short_stream() {
    let dynamic = dynamic(true, 258, &ab_lengths(&[0, 1]))
        .code(0b00, 2)
        .code(0b01, 2)
        .code(0b11, 2)
        .code(0, 1)
        .code(0b10, 2)
        .finish();
    let fixed = fixed(fixed(fixed(header(true, 1), 97), 259).code(0, 5), 256).finish();
    let stored = header(true, 0).bytes(&[3, 0, 0xFC, 0xFF, 1, 2, 3]).finish();
    for stream in [dynamic, fixed, stored] {
        assert!(inflate(&stream).is_ok());
        for len in 0..stream.len() {
            let got = inflate(&stream[..len]);
            assert_eq!(got, Err(Error::Truncated { at: len as u64 }), "{len}");
        }
    }
}

/// A fixed block of one byte and `matches` copies of 258 bytes from one back: about 258 bytes
/// out for each 13 bits in.
fn bomb(matches: usize) -> Vec<u8> {
    let mut w = fixed(header(true, 1), 0);
    for _ in 0..matches {
        w = fixed(w, 285).code(0, 5);
    }
    fixed(w, 256).finish()
}

#[test]
fn stops_a_decompression_bomb_at_the_allocation_limit() {
    let data = bomb(4000);
    let out = inflate(&data).unwrap();
    assert_eq!(out.len(), 1 + 4000 * 258);
    let limits = Limits {
        max_allocation: 1 << 19,
        ..Limits::default()
    };
    let got = run(&data, &limits);
    assert!(
        matches!(
            got,
            Err(Error::TooLarge {
                limit: Limit::Allocation,
                ..
            })
        ),
        "{got:?}"
    );
    // Output that fits is never given more room than the limit, however it grew.
    let limits = Limits {
        max_allocation: 1_032_001,
        ..Limits::default()
    };
    let out = run(&data, &limits).unwrap();
    assert_eq!(out.len(), 1_032_001);
    assert!(out.capacity() <= 1_032_001);
}
