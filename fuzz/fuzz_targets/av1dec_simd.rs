//! Runs pieria-av1dec's vector code and its twins in plain Rust on any numbers and checks they
//! agree, bit for bit: the CDEF filter over a block with absent neighbours among its samples;
//! the interpolation filters across and down, from samples of 8 and of 10 bits and from what a
//! filter across left, at every size, filter and position, from data that ends with the last
//! number read; both passes of the Wiener filter; symbols of four read one after another with the
//! same CDF; the inverse transforms of every size and type; the CDEF filter over a block of
//! bytes, with and without absent neighbours, over blocks side by side and the costs of its directions; the rows of a picture
//! written out; and the loop filter at eight places of an edge.

#![no_main]

use libfuzzer_sys::fuzz_target;
use pieria_av1dec::twins::{self, ABSENT, Cdef, CdefBytes, Filter, From};

fuzz_target!(|data: &[u8]| {
    let Some((head, body)) = data.split_first_chunk::<12>() else {
        return;
    };
    if body.is_empty() {
        return;
    }
    let mut bytes = body.iter().copied().cycle();
    let mut number = || i16::from_le_bytes([bytes.next().unwrap_or(0), bytes.next().unwrap_or(0)]);
    match head[0] % 8 {
        0 => {
            let stride = 24;
            let from = 3 * stride + 8;
            let mut lines: Vec<u16> = (0..stride * 14)
                .map(|_| match number() as u16 {
                    v if v >> 13 == 7 => ABSENT,
                    v => v & 1023,
                })
                .collect();
            // The block's own samples are in the frame.
            for row in 0..8 {
                for s in &mut lines[from + row * stride..][..8] {
                    *s &= 1023;
                }
            }
            let place =
                |v: u8| (isize::from(v % 5) - 2) * stride as isize + isize::from(v / 5 % 5) - 2;
            let block = Cdef {
                lines: &lines,
                stride,
                from,
                places: [1, 2, 3, 4, 5, 6].map(|i| place(head[i])),
                weights: if head[7] & 1 == 0 { [4, 2] } else { [3, 3] },
                strengths: [head[8], head[9]].map(|v| u16::from(v % 61)),
                shifts: [head[10], head[11]].map(|v| u32::from(v % 9)),
            };
            for wide in [false, true] {
                for (primary, secondary) in [(true, true), (true, false), (false, true)] {
                    let [vector, twin] = twins::cdef(&block, wide, primary, secondary);
                    assert_eq!(vector, twin);
                }
            }
        }
        1 | 2 => {
            let [w, h] = [head[1], head[2]].map(|v| 2usize << (v % 7));
            let stride = w + 7 + usize::from(head[3] % 8);
            let by = Filter {
                size: [w, h],
                stride,
                down: head[4] & 1 == 1,
                filter: usize::from(head[5]),
                position: usize::from(head[6]),
                compound: head[4] & 2 == 2,
            };
            // The last tap a filter reads: the first two have six, the last two four in the
            // middle, and the fourth two.
            let last = [6, 6, 7, 4, 5, 5][by.filter % 6];
            let len = (h - 1) * stride + last * if by.down { stride } else { 1 } + w;
            let numbers: Vec<i16> = (0..len).map(|_| number()).collect();
            let small: Vec<u8> = numbers.iter().map(|&v| v as u8).collect();
            let words: Vec<u16> = numbers.iter().map(|&v| v as u16 & 1023).collect();
            let rows: Vec<i16> = numbers.iter().map(|&v| v.clamp(-7161, 23530)).collect();
            for from in [From::Bytes(&small), From::Words(&words), From::Rows(&rows)] {
                let [vector, twin] = twins::interpolate(from, by);
                assert_eq!(vector, twin);
            }
        }
        3 => {
            let width = 1 + usize::from(head[1] % 64);
            let depth = if head[2] & 1 == 0 { 8 } else { 10 };
            let coded = [
                i16::from(head[3] % 16) - 5,
                i16::from(head[4] % 32) - 23,
                i16::from(head[5] % 64) - 17,
            ];
            let samples: Vec<u16> = (0..width + 6)
                .map(|_| number() as u16 & ((1 << depth) - 1))
                .collect();
            let mids: Vec<i16> = (0..7 * width).map(|_| number()).collect();
            let [vector, twin] = twins::wiener(&samples, &mids, width, depth, coded);
            assert_eq!(vector, twin);
        }
        4 => {
            let mut entries = [0; 3].map(|_| number() as u16 % 32767 + 1);
            entries.sort_unstable();
            let [a, b, c] = entries;
            let cdf = [a, b, c, 32768, u16::from(head[1] % 33)];
            let from: Vec<(u64, u32)> = (0..1 + usize::from(head[2] % 64))
                .map(|_| {
                    let range = 32768 + u32::from(number() as u16 % 32768);
                    let value = u64::from(number() as u16) % u64::from(range);
                    (value << 48 | u64::from(number() as u16), range)
                })
                .collect();
            let [vector, twin] = twins::symbols(cdf, &from, head[3] & 1 == 1);
            assert_eq!(vector, twin);
        }
        5 => {
            let which = [usize::from(head[1] % 19), usize::from(head[2] % 16)];
            let depth = if head[3] & 1 == 0 { 8 } else { 10 };
            // As many bits as the coefficients of either kind of lanes come with.
            let fall = u32::from(head[4] % 16);
            let coefs: Vec<(usize, usize, i32)> = (0..1 + usize::from(head[5] % 32))
                .map(|_| {
                    let [row, col] = number().to_le_bytes().map(usize::from);
                    let reach = 1 + usize::from(head[6] % 32);
                    (row % reach, col % reach, (i32::from(number()) * 4) >> fall)
                })
                .collect();
            for narrow in [false, true] {
                let mut sample = || number() as u16;
                let both = twins::transform(which, &coefs, depth, &mut sample, narrow);
                if let Some([vector, twin]) = both {
                    assert_eq!(vector, twin);
                }
            }
        }
        6 => {
            let place = |v: u8| [isize::from(v % 5) - 2, isize::from(v / 5 % 5) - 2];
            let block = CdefBytes {
                window: [(); 12].map(|()| [(); 16].map(|()| number() as u8)),
                there: [(); 12].map(|()| number() as u16),
                places: [1, 2, 3, 4, 5, 6].map(|i| place(head[i])),
                weights: if head[7] & 1 == 0 { [4, 2] } else { [3, 3] },
                strengths: [u16::from(head[8] % 16), u16::from(head[9] % 5)],
                shifts: [head[10], head[11]].map(|v| u32::from(v % 9)),
            };
            for size in [[8, 8], [4, 4], [4, 8]] {
                for (primary, secondary) in [(true, true), (true, false), (false, true)] {
                    let [vector, twin] = twins::cdef_bytes(&block, size, primary, secondary);
                    assert_eq!(vector, twin);
                }
            }
            let rows = [(); 8].map(|()| [(); 8].map(|()| i16::from(number() as i8)));
            let [vector, twin] = twins::costs(&rows);
            assert_eq!(vector, twin);
            let rows = [(); 12].map(|()| [(); 80].map(|()| number() as u8));
            let [vector, twin] = twins::cdef_direction(&rows, usize::from(head[2] % 73));
            assert_eq!(vector, twin);
            let rows = [(); 12].map(|()| [(); 68].map(|()| number() as u8));
            let (strength, shift) = (u16::from(head[9] % 5), u32::from(head[11] % 9));
            let [vector, twin] = twins::cdef_cross(&rows, head[1], strength, shift);
            assert_eq!(vector, twin);
            let (stride, rows) = (1 + usize::from(head[3] % 100), usize::from(head[4] % 4));
            let width = usize::from(head[5]) % (stride + 1);
            let mut plane = || (0..stride * rows).map(|_| number() as u8).collect::<Vec<u8>>();
            let (u, v) = (plane(), plane());
            for up in [None, Some(u32::from(head[6] % 9))] {
                let shape = [stride, width, rows, usize::from(head[7] % 70)];
                let [vector, twin] = twins::written(&u, &v, shape, up);
                assert_eq!(vector, twin);
            }
        }
        _ => {
            let depth = if head[1] & 1 == 0 { 8 } else { 10 };
            let most = (1 << depth) - 1;
            // Samples close to each other, so that every filter is used.
            let (from, spread) = (number() as u16 & most, 1 << (head[2] % 11));
            let mut sample = || (from + number() as u16 % spread).min(most);
            let lines = [(); 14].map(|()| [(); 8].map(|()| sample()));
            let limits = [3, 4, 5].map(|i| {
                let limit = u16::from(head[i]) << (depth - 8);
                [(); 8].map(|()| limit.saturating_sub(number() as u16 % 4))
            });
            for len in [4, 6, 8, 16] {
                let [vector, twin] = twins::deblock(&lines, limits, len, depth);
                assert_eq!(vector, twin);
            }
        }
    }
});
