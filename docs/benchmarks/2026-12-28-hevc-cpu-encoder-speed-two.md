# H.265 encoding on the processor: vector code past interpolation, 2026-12-28

`pieria-hevcenc` against ffmpeg's libx265 at `-preset veryfast`, before and after the transforms,
the sums that compare blocks, the sample adaptive offset, the order levels are coded in and the
interpolation of 10-bit samples went through vector code. The streams are the same bytes as
before.

On the low-power x86-64 machine Pieria took 1.1 to 1.5 times libx265's wall time on the four jobs
below. Now it takes 0.67 to 0.98 times, with an eighth to a quarter of its memory. The job at 1920x816
and 8 Mbit/s is the closest: 2 % under.

## Before and after

x86-64, 4 cores, SSE4.2 and no AVX, glibc build, the machine reserved, 48 pictures: wall time,
processor time and peak memory. After and libx265 are the fastest of three runs in turn; before is
the fastest of two in an earlier session, where libx265 took the same times within 0.04 s.

| Job | Before | After | libx265 | Wall |
|---|---|---|---|---:|
| 330 s, 28 and CRF 26 | 2.49 s, 9.8 s, 30 MiB | 1.56 s, 6.1 s, 29 MiB | 2.17 s, 7.5 s, 243 MiB | 0.72 x |
| 560 s, 28 and CRF 26 | 4.01 s, 15.8 s, 28 MiB | 2.53 s, 9.9 s, 29 MiB | 3.02 s, 10.9 s, 239 MiB | 0.84 x |
| 560 s, 34 and CRF 32 | 2.75 s, 10.8 s, 28 MiB | 1.70 s, 6.7 s, 29 MiB | 2.54 s, 8.8 s, 238 MiB | 0.67 x |
| 560 s at 1920x816, 8 Mbit/s | 12.84 s, 50.7 s, 101 MiB | 8.31 s, 32.4 s, 97 MiB | 8.51 s, 32.7 s, 395 MiB | 0.98 x |

The excerpt from 560 s with a little noise added, at 10 bits, quantiser 28 and CRF 26: 6.70 s
before, 3.13 s after, and libx265 3.83 s in a single run.

aarch64, 4 threads, thousand millions of instructions, which hardly vary, and processor time
beside other work, so provisional, the fastest of three runs. The earlier build ran in the same
session as the later one at 10 bits only:

| Job | Before | After |
|---|---|---|
| 560 s, 28 | 83.6, 4.15 s | 68.6, 3.48 s |
| 560 s at 1920x816, 8 Mbit/s | 269.8, 13.65 s | 223.6, 11.56 s |
| 560 s at 10 bits, 28 | 49.8, 2.60 s | 38.7, 2.15 s |

The 10-bit clip on aarch64 has 24 pictures and other low bits than the one on x86-64.

## With the later quality work

The figures above are of streams from before the rate control followed what later pictures are
predicted from. With that, and the look ahead's search on the same vector code for absolute
differences, on the same machine in one session: the fastest of three runs in turn, before of
one. All builds write the same bytes.

| Job | Before | After | libx265 | Wall |
|---|---|---|---|---:|
| 330 s, 28 and CRF 26 | 2.53 s, 9.8 s, 29 MiB | 1.48 s, 5.8 s, 29 MiB | 2.17 s, 7.5 s, 242 MiB | 0.68 x |
| 560 s, 28 and CRF 26 | 4.02 s, 15.8 s, 28 MiB | 2.47 s, 9.7 s, 28 MiB | 3.05 s, 10.9 s, 239 MiB | 0.81 x |
| 560 s, 4 Mbit/s | 5.94 s, 23.1 s, 47 MiB | 3.78 s, 14.6 s, 47 MiB | 4.02 s, 14.4 s, 241 MiB | 0.94 x |
| 560 s at 1920x816, 8 Mbit/s | 13.33 s, 51.9 s, 98 MiB | 8.32 s, 32.6 s, 97 MiB | 8.57 s, 32.8 s, 393 MiB | 0.97 x |

The look ahead's part of that is 5 to 6 % of the wall time: 8.88 s without it at 1920x816, which
is 4 % over libx265.

## What each step took on x86-64

Wall time at quantiser 28 and at 1920x816 to 8 Mbit/s:

| Step | 330 s | 560 s | 1920x816 |
|---|---:|---:|---:|
| as it was | 2.49 s | 4.01 s | 12.84 s |
| transforms and quantising, past what leaves no level | 1.92 s | 3.15 s | 10.25 s |
| blocks compared whole, fewer lines looked up | 1.73 s | 2.77 s | 9.01 s |
| sample adaptive offset, turning blocks in place | 1.58 s | 2.57 s | 8.43 s |
| levels in the scan's order, squared differences | 1.56 s | 2.53 s | 8.31 s |

## Kernels by themselves

Nanoseconds a call on the same machine, from the `kernels` example, the twin in plain Rust and
SSE4.1:

| Kernel | Twin | SSE4.1 |
|---|---:|---:|
| levels of a residual within 4, 8x8 | 317 | 70 |
| the same, 32x32 | 17 380 | 2 614 |
| inverse transform, 16x16, 4 lines used | 690 | 274 |
| the same, 32x32, all | 17 516 | 3 099 |
| what a prediction leaves, 8x8 | 429 | 100 |
| the same, 32x32 | 1 187 | 700 |
| absolute differences, 16x16 | 124 | 64 |
| offsets' sums, a line of 64 in one direction | 284 | 52 |
| offsets added, a line of 64 | 211 | 16 |
| lines for columns, 32x32 | 911 | 388 |
| levels in the scan's order, 4x4 | 18 | 6.5 |
| squared differences, 8x8 | 49 | 53 |
| the same, 32x32 | 343 | 226 |
| 10 bits across, 16x16, eight taps | 1 020 | 186 |
| 10 bits down, 16x16, eight taps | 1 070 | 265 |

The twin of what a prediction leaves goes through the vector code for 8x8 sums, as the encoder did
before. Squared differences gained nothing at 8x8, so blocks under 16 go through the twin.

## What is left

Shares of the processor time on the same machine before the look ahead's search changed, by
samples every millisecond: 16,785 of the excerpt from 560 s at 4 Mbit/s and 23,998 at 1920x816
and 8 Mbit/s.

| | 4 Mbit/s | 8 Mbit/s |
|---|---:|---:|
| what predictions leave, with the 8x8 sums | 15.7 % | 15.1 % |
| the look ahead's sums of differences, plain Rust | 6.3 % | 6.5 % |
| rounding a prediction from one picture, plain Rust | 5.1 % | 5.2 % |
| absolute differences of whole blocks | 4.6 % | 5.1 % |
| interpolation across | 5.0 % | 4.4 % |
| copying and clearing memory | 4.3 % | 4.5 % |
| angular intra modes | 3.8 % | 4.0 % |
| looking up a prediction's lines | 4.2 % | 3.9 % |
| interpolation down again | 3.7 % | 3.4 % |
| forward transform | 3.5 % | 3.4 % |

At 10 bits, sums of absolute differences are the largest at 12 %, in plain Rust.
