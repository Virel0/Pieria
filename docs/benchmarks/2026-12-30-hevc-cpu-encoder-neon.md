# H.265 encoding on the processor: scaling and the inverse transform with NEON, 2026-12-30

`pieria-hevcenc` on aarch64 before and after scaling and its inverse transform have NEON code, which
x86-64 already had with SSE4.1. Encodes take 7 to 8 % fewer cycles at a constant quality and 12 to
19 % fewer to a bit rate, and every stream has the same bytes as before.

At a constant quality Pieria takes 0.5 to 0.95 times the cycles of libx265 at `-preset medium`. To a
bit rate it takes 0.8 to 1.0 times those of `-preset veryfast` at 10 bits, but 1.3 times at 8 bits,
where it is still slower.

## The loops by themselves

Nanoseconds a call at 8 bits, from the `kernels` example, the least of three runs of it. The
coefficients fill the square of the size named in the block's first corner; the rest is zeros.

| Block | Coefficients | Twin | NEON | |
|---|---|---:|---:|---:|
| 4x4 | 1x1 | 20.4 | 13.9 | 1.5 x |
| 4x4 | 4x4 | 48.4 | 13.9 | 3.5 x |
| 8x8 | 1x1 | 36.4 | 8.4 | 4.3 x |
| 8x8 | 2x2 | 63.0 | 25.9 | 2.4 x |
| 8x8 | 4x4 | 94.5 | 28.9 | 3.3 x |
| 8x8 | 8x8 | 163.4 | 34.0 | 4.8 x |
| 16x16 | 1x1 | 103.4 | 24.9 | 4.2 x |
| 16x16 | 2x2 | 151.7 | 59.2 | 2.6 x |
| 16x16 | 4x4 | 223.9 | 74.6 | 3.0 x |
| 16x16 | 16x16 | 735.8 | 147.6 | 5.0 x |
| 32x32 | 1x1 | 474.8 | 82.9 | 5.7 x |
| 32x32 | 2x2 | 711.0 | 196.2 | 3.6 x |
| 32x32 | 4x4 | 1,122.1 | 215.2 | 5.2 x |
| 32x32 | 32x32 | 7,337.5 | 830.8 | 8.8 x |

Lines and columns after the last coefficient aren't multiplied, in steps of 1, 2, 4, 8, 16 and 32,
and a block that holds its mean alone is filled with one value.

| Scaling | Twin | NEON | |
|---|---:|---:|---:|
| 4x4 | 5.9 | 4.4 | 1.3 x |
| 8x8 | 8.4 | 5.6 | 1.5 x |
| 16x16 | 26.3 | 17.6 | 1.5 x |
| 32x32 | 113.9 | 77.2 | 1.5 x |

The example gave scaling fixed numbers before, for which the compiler made the twin a loop of its own
that was as fast as NEON. The encoder's numbers aren't known when it is compiled, so the example hides
them now.

## Whole encodes

Four threads each, the programs in turn, medians of seven runs. The machine was busy with other work,
so cycles say the most, and wall time isn't given: it varied up to twofold for the same program. The
jobs are a quality of 20 against `-preset medium -crf 20`, and 3 Mbit/s (5 at 1920x816) with a cap of
1.5 times that and a buffer of two seconds of the cap, against `-preset veryfast`. Clips A to D have
144, 96, 72 and 96 pictures.

| Clip | Job | Cycles, thousand millions | | Processor time | libx265 |
|---|---|---|---:|---|---|
| A, 1280x544, 8 bits | quality | 18.8 to 17.3 | -8 % | 5.70 s to 5.08 | 21.8, 6.55 s |
| B, 1920x816, 8 bits | quality | 36.0 to 33.4 | -7 % | 10.24 s to 9.28 | 35.0, 9.75 s |
| C, 1280x544, 10 bits | quality | 9.0 to 8.3 | -7 % | 2.83 s to 2.62 | 15.4, 4.99 s |
| D, 1280x544, 10 bits | quality | 24.7 to 23.1 | -7 % | 7.58 s to 7.09 | 31.2, 9.79 s |
| A | rate | 36.2 to 29.1 | -19 % | 9.99 s to 8.04 | 22.9, 6.37 s |
| B | rate | 47.9 to 41.6 | -13 % | 14.72 s to 12.54 | 31.2, 9.70 s |
| C | rate | 19.5 to 16.7 | -14 % | 5.99 s to 5.14 | 20.2, 6.52 s |
| D | rate | 32.2 to 28.4 | -12 % | 9.67 s to 8.53 | 28.4, 8.85 s |

| Clip | Bytes at a quality | libx265's | Bytes to a rate | libx265's |
|---|---:|---:|---:|---:|
| A | 651,139 | 868,298 | 2,504,563 | 2,297,433 |
| B | 1,360,703 | 1,411,692 | 2,620,039 | about 2,158,000 |
| C | 210,923 | 303,044 | 903,173 | about 939,000 |
| D | 516,600 | 674,049 | 1,561,687 | about 1,548,000 |

The streams weren't made to match libx265's quality here, only to run the same jobs. Peak memory
was 57 to 159 MiB for Pieria, before and after alike, and 249 to 431 for libx265.

## Where the time goes now

Samples of one thread with the new transform, clip A to a rate and at a quality, and clip C to a
rate:

| | A, rate | A, quality | C, rate |
|---|---:|---:|---:|
| interpolation (plain Rust) | 18 % | 24 % | 19 % |
| counting the bits of levels | 17 % | 4 % | 11 % |
| Hadamard sums (NEON) | 15 % | 13 % | 16 % |
| forward transform and levels (NEON) | 8 % | 7 % | 8 % |
| search at whole samples (plain Rust) | 7 % | 7 % | 13 % |
| inverse transform (NEON) | 4 % | 2 % | 3 % |

Interpolation is the largest part that is still the twin's on aarch64. NEON a line at a time lost
to it before (`2026-12-28-hevc-cpu-encoder-kernels.md`); a whole block at a time, which made x86-64
faster, hasn't been tried there.
