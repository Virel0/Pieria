use super::*;

/// Bands of 4 to 32 lines with magnitudes up to a band's own limit, some all zero.
fn bands(seed: u32) -> Vec<Vec<i32>> {
    let mut x = seed | 1;
    let mut next = move || {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        x
    };
    (0..40)
        .map(|_| {
            let width = 4 * (1 + next() as usize % 8);
            let most = [0, 0, 1, 2, 3, 6, 11, 40, 300][next() as usize % 9];
            (0..width)
                .map(|_| (next() % (2 * most + 1)) as i32 - most as i32)
                .collect()
        })
        .collect()
}

/// The bits of `books` counted from scratch: section headers, spectral data, and a scale
/// factor bit for each band of zeros given a spectral book.
fn recount(bands: &[Vec<i32>], books: &[u8], short: bool) -> u32 {
    let mut total = 0;
    sections(books, |_, len| total += header_bits(len, short));
    for (lines, &b) in bands.iter().zip(books) {
        total += spectral_bits(b, lines);
        if b != 0 && lines.iter().all(|&v| v == 0) {
            total += 1;
        }
    }
    total
}

#[test]
fn the_choice_counts_its_own_bits_and_beats_simple_ones() {
    for seed in 1..40 {
        for short in [false, true] {
            let bands = bands(seed);
            let lines: Vec<&[i32]> = bands.iter().map(Vec::as_slice).collect();
            let most: Vec<i32> = bands
                .iter()
                .map(|b| b.iter().map(|v| v.abs()).max().unwrap_or(0))
                .collect();
            let mut books = vec![0u8; bands.len()];
            let bits = choose(&lines, &most, short, &mut Work::default(), &mut books);
            assert_eq!(bits, recount(&bands, &books, short), "{seed}");
            for (b, &m) in books.iter().zip(&most) {
                let holds = *b == 11 || book(*b).map_or(m == 0, |k| m <= k.largest);
                assert!(holds, "{seed}");
            }
            // Each band in its first book, and everything in book 11.
            let first: Vec<u8> = most.iter().map(|&m| first_book(m)).collect();
            assert!(bits <= recount(&bands, &first, short), "{seed}");
            assert!(
                bits <= recount(&bands, &vec![11; bands.len()], short),
                "{seed}"
            );
        }
    }
}

#[test]
fn long_sections_escape_their_length() {
    assert_eq!(header_bits(30, false), 9);
    assert_eq!(header_bits(31, false), 14);
    assert_eq!(header_bits(7, true), 10);
    assert_eq!(header_bits(6, true), 7);
}
