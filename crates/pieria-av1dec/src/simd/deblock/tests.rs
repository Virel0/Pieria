//! The loop filter's lanes against the twin's.

use super::with_twin;
use crate::simd::tests::Random;

#[test]
fn eight_places_filtered_are_the_twin_s() {
    let mut random = Random(0x2545_f491_4f6c_dd1d);
    let rounds = if cfg!(miri) { 12 } else { 4000 };
    let mut used = [[0; 3]; 4];
    for round in 0..rounds {
        let depth = [8, 10][round & 1];
        let most = (1 << depth) - 1;
        let spread = [2, 5, 24, 1 << depth][random.below(4) as usize];
        let from = random.below(u64::from(most) + 1) as u16;
        // The two sides of the edge a step apart.
        let step = random.below(24) as u16;
        let mut line = 0;
        let lines = [(); 14].map(|()| {
            line += 1;
            let from = if line > 7 { from + step } else { from };
            [(); 8].map(|()| (from + random.below(spread) as u16).min(most))
        });
        let limits =
            [64, 200, 16].map(|most| [(); 8].map(|()| (random.below(most) as u16) << (depth - 8)));
        for (used, len) in used.iter_mut().zip([4, 6, 8, 16]) {
            let [got, want] = with_twin(&lines, limits, len, depth);
            assert_eq!(
                got, want,
                "{len} samples, {depth} bits: {lines:?} {limits:?}"
            );
            for (n, here) in used.iter_mut().zip(got.2) {
                *n += usize::from(here);
            }
        }
    }
    if !cfg!(miri) {
        let [four, six, eight, all] = used;
        let reached = [four[0], six[0], six[1], eight[1], all[1], all[2]];
        assert!(reached.iter().all(|&n| n > 100), "{used:?}");
    }
}

/// Takes the first samples of rows of every length up to ten, of bytes and of 16-bit numbers,
/// adds what `add` holds to each, and gives them back to rows as long.
struct ThereAndBack<'a> {
    bytes: &'a [u8; 10],
    words: &'a [u16; 10],
    add: &'a [u16; 8],
    out: &'a mut Vec<(Vec<u8>, Vec<u16>)>,
}

impl crate::deblock::lines::Job for ThereAndBack<'_> {
    #[inline(always)]
    fn run<V: crate::deblock::lines::Eight>(self, has: V::Has) {
        let add = V::load(has, self.add);
        for len in 0..=10 {
            let (mut bytes, mut words) = (vec![0xAA; len], vec![0xAAAA; len]);
            V::take(has, &self.bytes[..len])
                .plus(add)
                .give(&mut bytes[..]);
            V::take(has, &self.words[..len])
                .plus(add)
                .give(&mut words[..]);
            self.out.push((bytes, words));
        }
    }
}

#[test]
fn samples_are_taken_from_rows_and_given_back_as_the_twin_does() {
    let mut random = Random(0x9e37_79b9_7f4a_7c15);
    for round in 0..if cfg!(miri) { 4 } else { 200 } {
        let bytes = [(); 10].map(|()| random.below(256) as u8);
        let words = [(); 10].map(|()| random.below(1024) as u16);
        // Sums past a byte too: a row takes the low bits.
        let add = [(); 8].map(|()| random.below([1, 4, 300][round % 3]) as u16);
        let (mut vector, mut plain) = (Vec::new(), Vec::new());
        let job = |out| ThereAndBack {
            bytes: &bytes,
            words: &words,
            add: &add,
            out,
        };
        super::run(job(&mut vector));
        super::twin(job(&mut plain));
        assert_eq!(vector, plain, "{bytes:?} {words:?} {add:?}");
        for (len, (got_bytes, got_words)) in plain.iter().enumerate() {
            // Eight at most, and nothing past them.
            let n = len.min(8);
            let sum = |i: usize, s: u16| s.wrapping_add(add[i]);
            let want: Vec<u16> = (0..n).map(|i| sum(i, words[i])).collect();
            assert_eq!(
                (&got_words[..n], &got_words[n..]),
                (&want[..], &vec![0xAAAA; len - n][..])
            );
            let want: Vec<u8> = (0..n).map(|i| sum(i, bytes[i].into()) as u8).collect();
            assert_eq!(
                (&got_bytes[..n], &got_bytes[n..]),
                (&want[..], &vec![0xAA; len - n][..])
            );
        }
    }
}

/// Two levels' values in the halves of a register.
struct Halves<'a>(u16, u16, &'a mut [u16; 8]);

impl crate::deblock::lines::Job for Halves<'_> {
    #[inline(always)]
    fn run<V: crate::deblock::lines::Eight>(self, has: V::Has) {
        *self.2 = V::halves(has, self.0, self.1).store();
    }
}

#[test]
fn each_half_of_the_places_takes_its_own_value() {
    for (a, b) in [(0, 0), (1, 2), (0x8000, 0x7FFF), (0xFFFF, 0), (0, 0xFFFF)] {
        let mut got = [0; 8];
        super::run(Halves(a, b, &mut got));
        assert_eq!(got, [a, a, a, a, b, b, b, b]);
    }
}
