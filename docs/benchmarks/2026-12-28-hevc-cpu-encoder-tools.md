# H.265 encoding on the processor: two coding tools and interpolation, 2026-12-28

`pieria-hevcenc` at a constant quantiser against ffmpeg's libx265 at `-preset veryfast -crf`, on
the four film excerpts of `2026-12-28-hevc-cpu-encoder.md`, before and after sample adaptive
offset, motion vectors predicted from other pictures' motion, and interpolation of whole blocks
with SSE4.1. 26 streams made on aarch64 and by the x86-64 build, emulated, were the same, and the
three checked on the low-power x86-64 machine decoded in ffmpeg to the encoder's
reconstruction.

At the same SSIM Pieria now takes 4.6 % fewer bits than libx265 on average, where it took 2.6 %
more. On a low-power x86-64 machine with 4 threads it needs 1.1 to 1.6 times libx265's wall time,
so the speed rule still isn't met there; on aarch64 with 12 threads 0.6 to 1.1 times.

## Before and after

BD-rate by SSIM of all planes over quantisers 24 to 36, against libx265 and against the encoder as
it was; instructions on aarch64 for the excerpts from 330, 560 and 700 s at quantiser 28
together, in thousand millions, which vary by about 1 % from run to run:

| | Before | With offsets | And vectors from other pictures |
|---|---:|---:|---:|
| BD-rate, 100 s | -16.5 % | -19.2 % | -18.3 % |
| 330 s | +4.2 % | -4.7 % | -7.1 % |
| 560 s | -2.4 % | -4.2 % | -6.6 % |
| 700 s | +24.9 % | +15.2 % | +13.7 % |
| mean | +2.6 % | -3.2 % | -4.6 % |
| mean against before | | -5.3 % | -6.5 % |
| Instructions | 204 | 207 | 205 |

x86-64, 4 cores, SSE4.2 and no AVX, glibc build, the machine reserved, the faster of two runs:
wall time, processor time and peak memory.

| Job | Before | After | libx265 | Wall |
|---|---|---|---|---:|
| 330 s, 28 and CRF 26 | 3.56 s, 13.9 s, 30 MiB | 2.88 s, 11.3 s, 29 MiB | 2.17 s, 7.5 s, 242 MiB | 1.3 x |
| 330 s, 34 and CRF 32 | 2.54 s, 9.9 s, 28 MiB | 2.05 s, 8.1 s, 29 MiB | 1.81 s, 6.2 s, 242 MiB | 1.1 x |
| 560 s, 28 and CRF 26 | 5.84 s, 23.0 s, 27 MiB | 4.89 s, 19.2 s, 28 MiB | 3.02 s, 10.9 s, 240 MiB | 1.6 x |
| 560 s, 34 and CRF 32 | 3.95 s, 15.6 s, 27 MiB | 3.32 s, 13.0 s, 29 MiB | 2.56 s, 8.8 s, 239 MiB | 1.3 x |
| 560 s at 1920x816, 30 and CRF 28 | 10.51 s, 41.5 s, 49 MiB | 8.91 s, 35.2 s, 51 MiB | 6.07 s, 22.9 s, 393 MiB | 1.5 x |

aarch64, 16 cores, Pieria on 12 threads, all three timed in turn at a load average of about 40
from other work, so provisional, the fastest of six runs; quantiser 28 against CRF 26:

| Excerpt | Before | After | libx265 | Wall |
|---|---|---|---|---:|
| 100 s | 0.12 s, 0.8 s, 42 MiB | 0.12 s, 0.8 s, 43 MiB | 0.20 s, 0.9 s, 337 MiB | 0.6 x |
| 330 s | 0.32 s, 2.9 s, 53 MiB | 0.33 s, 2.9 s, 54 MiB | 0.37 s, 1.9 s, 356 MiB | 0.9 x |
| 560 s | 0.47 s, 4.9 s, 52 MiB | 0.49 s, 4.9 s, 57 MiB | 0.46 s, 2.8 s, 353 MiB | 1.1 x |
| 700 s | 0.23 s, 1.9 s, 46 MiB | 0.23 s, 1.9 s, 45 MiB | 0.30 s, 1.4 s, 365 MiB | 0.8 x |

## What each step took on x86-64

Wall time at quantiser 28:

| Step | 330 s | 560 s |
|---|---:|---:|
| as it was | 3.53 s | 5.83 s |
| sample adaptive offset | 3.63 s | 5.95 s |
| vectors from other pictures' motion | 3.66 s | 5.90 s |
| interpolation of whole blocks with SSE4.1 | 2.88 s | 4.89 s |

## What was tried

Sample adaptive offset, mean BD-rate against the encoder without it, and instructions. λ is what a
bit is held to cost in squared error elsewhere in the encoder:

| Offsets | Edges and bands | | Edges alone | |
|---|---:|---:|---:|---:|
| all pictures, not in blocks without levels | -3.5 % | 208.5 | -3.5 % | 208.7 |
| all pictures, every block | -4.1 % | 212.7 | | |
| reference pictures, not in blocks without levels | -3.5 % | 206.5 | | |
| reference pictures, every block | -4.1 % | 207.2 | -3.9 % | 207.7 |
| the same, a bit at λ/2 | -4.5 % | 208.2 | -4.5 % | 207.7 |
| the same, at 3λ/8 | | | -4.6 % | 208.0 |
| **the same, at λ/4 (taken, edges alone)** | -5.1 % | 208.6 | -5.1 % | 208.0 |
| the same, at λ/8 | | | -4.8 % | 208.9 |

These are trials with switches in the code. The choice taken, written out without them, came to
-5.3 % and 206.8. In all pictures but blocks without levels, with bands, a bit at λ/2 gave
-3.8 %, at 3λ/2 -3.1 % and at 2λ -2.3 %.

Vectors from other pictures' motion, against the encoder without offsets or them:

| Vectors | BD-rate | Instructions |
|---|---:|---:|
| **from list 1's picture, three merge candidates (taken)** | -6.5 % | 205.4 |
| from list 0's picture | -6.5 % | 206.0 |
| two merge candidates | -5.8 % | 201.2 |
| four | -6.8 % | 209.7 |
| five | -6.9 % | 214.2 |

## Interpolation by itself

Nanoseconds a block on the low-power x86-64 machine, from the `kernels` example, the luma filter
of eight taps, the twin in plain Rust and SSE4.1:

| Block | Across | | Down | | Down again | |
|---|---:|---:|---:|---:|---:|---:|
| 4x4 | 35.7 | 35.2 | 98 | 54 | 163 | 45 |
| 8x8 | 276 | 55 | 285 | 67 | 379 | 95 |
| 16x16 | 1 103 | 147 | 1 123 | 172 | 1 421 | 279 |
| 64x64 | 17 550 | 1 819 | 17 765 | 2 047 | 21 799 | 3 657 |

`2026-12-28-hevc-cpu-encoder-kernels.md` has 33 ns for the twin across a line of 64 and 104 for
SSE4.1. The compiler knew the filter's taps in that benchmark, as it can't in the encoder. With
the taps hidden from it the twin takes 273 ns on the same machine.
