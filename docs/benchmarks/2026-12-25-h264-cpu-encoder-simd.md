# H.264 encoding on the processor with vector code, 2026-12-25

`pieria-h264enc` with NEON and SSE4.1 (`docs/decisions/h264-cpu-encoder.md`) against the plain Rust
it had before. The streams are the same, byte for byte: checked at two quantisers and a rate on
the four 1080p clips of `2026-12-25-h264-cpu-encoder.md` on aarch64, on three of them at a rate on
x86-64, and by the checksums the crate's tests hold on both. So quality and rate are those of that
page.

## The loops alone

Nanoseconds a call, the least of twenty runs, from `cargo run --release -p pieria-h264enc
--features twins --example kernels`:

| Loop | aarch64, plain | NEON | x86-64, plain | SSE4.1 |
|---|---:|---:|---:|---:|
| Absolute differences, 16x16 | 7.7 | 3.4 | 23.6 | 16.9 |
| The same, 8x8 | 3.8 | 1.1 | 11.2 | 7.7 |
| 4x4 transforms' differences, 16x16 | 85.4 | 18.1 | 196.3 | 76.8 |
| The same, 8x8 | 22.8 | 4.5 | 85.1 | 20.6 |
| The same, 4x4 | 5.7 | 1.4 | 18.3 | 8.3 |
| 8x8 transforms' differences, 16x16 | 242.6 | 26.0 | 401.1 | 94.3 |
| The same, 8x8 | 58.7 | 6.2 | 91.1 | 23.3 |
| Samples at half places, 16x16 | 258.0 | 145.5 | 1331.8 | 645.7 |
| The same, 8x8 | 188.0 | 70.8 | 931.2 | 311.8 |
| Forward transform, 4x4 | 4.3 | 2.8 | 18.6 | 9.5 |
| The same, 8x8 | 15.1 | 8.6 | 75.4 | 30.8 |
| Quantisation, 4x4 | 2.4 | 1.5 | 8.0 | 4.7 |
| The same, 8x8 | 9.6 | 5.6 | 34.3 | 20.4 |

"Plain" is the twin as the compiler builds it for each architecture's baseline, vector
instructions included where it finds a use for them.

## One thread

Processor time at 10 Mbit/s and 1080 lines, 60 pictures of B and C and 150 of D; the fastest of
three runs on aarch64, under other work, and one run on x86-64, the machine reserved:

| Clip | aarch64, plain | NEON | x86-64, plain | SSE4.1 |
|---|---:|---:|---:|---:|
| B, clean | 2.85 s | 1.77 s | 9.18 s | 6.30 s |
| C, lightly noisy | 7.65 s | 4.13 s | 23.91 s | 14.60 s |
| D, cuts | 7.99 s | 4.89 s | 24.42 s | 16.80 s |

Left in plain Rust, by the profile of the same three clips on aarch64: the deblocking filter's
loops, 1.5 to 3 % together without the choice of strengths, the inverse transforms, under 3 %, and
the intra predictors, up to 7 % on clip C over several functions, none above 2.5 %. The largest single items are now the
samples at half places (6 to 9 %, vector code already), CABAC's residuals (2 to 8 %) and the
vector search's own bookkeeping, so the next gains must come from doing less.

## The host app's command

As in `2026-12-25-h264-cpu-encoder.md`, 210 pictures at 10 Mbit/s for 1080 lines and 5 for 720,
default threads: wall time, processor time and peak memory. x86-64, 4 cores without AVX, the
machine reserved, the fastest of two runs:

| Job | Vector code | Plain | libx264 | Wall against libx264 |
|---|---|---|---|---:|
| B, 1080 | 5.63 s, 22.1 s, 87 MiB | 7.86 s, 31.0 s, 87 MiB | 3.96 s, 14.2 s, 397 MiB | 1.4 x |
| C, 1080 | 13.39 s, 53.0 s, 93 MiB | 21.91 s, 86.9 s, 91 MiB | 4.80 s, 18.0 s, 388 MiB | 2.8 x |
| D, 1080 | 7.11 s, 28.1 s, 93 MiB | 10.65 s, 42.1 s, 92 MiB | 3.35 s, 11.3 s, 389 MiB | 2.1 x |
| B, 720 | 3.74 s, 14.5 s, 139 MiB | 5.22 s, 20.4 s, 143 MiB | 2.25 s, 8.1 s, 240 MiB | 1.7 x |
| C, 720 | 6.00 s, 23.5 s, 140 MiB | 9.36 s, 36.8 s, 146 MiB | 2.45 s, 9.1 s, 243 MiB | 2.4 x |
| D, 720 | 4.01 s, 15.5 s, 147 MiB | 5.65 s, 22.0 s, 148 MiB | 2.00 s, 6.9 s, 238 MiB | 2.0 x |

aarch64, 16 cores, other work on the machine throughout (load average about 9 before each run), so
provisional; the fastest of six runs or more:

| Job | Vector code | Plain | libx264 | Wall against libx264 |
|---|---|---|---|---:|
| B, 1080 | 0.72 s, 8.0 s, 120 MiB | 1.16 s, 13.2 s, 118 MiB | 0.51 s, 5.2 s, 646 MiB | 1.4 x |
| C, 1080 | 1.46 s, 16.4 s, 121 MiB | 2.72 s, 31.2 s, 122 MiB | 0.59 s, 6.7 s, 566 MiB | 2.5 x |
| D, 1080 | 0.96 s, 10.2 s, 121 MiB | 1.61 s, 17.9 s, 122 MiB | 0.47 s, 4.2 s, 651 MiB | 2.0 x |
| B, 720 | 0.50 s, 5.4 s, 162 MiB | 0.78 s, 8.8 s, 158 MiB | 0.30 s, 2.8 s, 327 MiB | 1.7 x |
| C, 720 | 0.61 s, 7.2 s, 162 MiB | 1.20 s, 14.0 s, 160 MiB | 0.31 s, 3.3 s, 326 MiB | 2.0 x |
| D, 720 | 0.49 s, 5.0 s, 166 MiB | 0.70 s, 8.2 s, 165 MiB | 0.27 s, 2.4 s, 327 MiB | 1.8 x |

The speed rule isn't met: 1.4 to 2.8 times libx264's wall time, with 19 to 62 % of its peak memory.
