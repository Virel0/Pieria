# AV1 encoder: the motion search's sums and CDEF's filter, 2026-12-19

With its buffers kept (`2026-12-19-av1-buffers.md`), preset 5's time on one thread was the
work itself: on x86-64 the fast motion search's sums of absolute differences took a third of
a clip of noise, and CDEF 15 % of a clip that codes few residuals. Five changes to those
loops, every stream the same byte for byte (`docs/decisions/av1-encoder.md`):

- **Rows above and below the reference read whole.** A block that reached past the
  reference's edge had every sample clamped into the plane on its own. A 1080p frame's last
  row of superblocks reaches below it, and on noise, where no search ends early, that path
  held 9 % of the encode's samples on x86-64. A row whose columns lie in the plane is now
  read from the plane's first or last row, the same samples.
- **A block's sum in one call** (`simd::rows`), with SSE2 code on x86-64, where the
  compiler's own widened four samples at a time. On aarch64 the compiler's code for the
  twin stays: hand-written NEON a row at a time measured slower (36.1 against 33.4 billion
  instructions on clip A).
- **A sum stops once its vector can't win.** The search only asks whether a vector costs
  less than the best so far, so a sum that has reached that cost, looked at every four
  rows, need not be finished. The bound is the least sum whose cost is the best's or more,
  worked out with the cost's own rounding, so no choice changes.
- **CDEF's filter in NEON and SSE4.1** (`simd::cdef`). The compiler left the plain loop one
  sample at a time on both: a block of 8 × 8 with twelve neighbours takes 153 ns against
  1,055 ns on aarch64.
- **The quantizer's steps once a block.** Each coefficient divided twice to find its
  largest level and called `floor`, which x86-64 without SSE4.1 reaches through a library
  call; the two steps and limits are now worked out once, and the conversion's own rounding
  toward zero is the floor of a value never below zero.

Measured as `2026-12-18-av1-speed-rule.md` lays down, with `bench/av1_speed.py --presets 5
--tools deblock,cdef --tiles u:1:1`, against ffmpeg's `libsvtav1` at preset 10 on the same
machine, the x86-64 builds linked against glibc. In short: the twelve encodes take 14 %
less wall time on 16 threads on aarch64 and 19 % less on 4 threads on x86-64, where their
total, 29.5 s, is now under SVT-AV1's 33.7 s and nine of the twelve take less than
SVT-AV1's, against five before. The speed rule is not met: preset 5 takes 1.1 to 2.2 times
SVT-AV1's wall time on aarch64 and 0.6 to 1.3 times on x86-64.

## Step by step

20 frames at quantizer 100, four tiles, the deblocking filter and CDEF. On x86-64 the least
of three runs, processor time on one thread and wall time on four, in seconds:

| | Clip A, 1 thread | 4 threads | Clip B, 1 thread | 4 threads | Clip C, 4 threads |
|---|---|---|---|---|---|
| Buffers kept, before these | 5.71 | 1.91 | 1.96 | 0.73 | 1.11 |
| A row's sum in SSE2 | 5.44 | 1.84 | 1.94 | 0.71 | 1.08 |
| Rows past the edge, a block a call, the stop | 4.67 | 1.62 | 1.81 | 0.69 | 1.01 |
| CDEF in SSE4.1 | 4.27 | 1.50 | 1.55 | 0.61 | 0.88 |

On aarch64, billions of instructions on one thread, the fourth column twelve key frames of
clip B:

| | Clip A | Clip B | Clip C | Key frames |
|---|---|---|---|---|
| Buffers kept, before these | 33.3 | 10.8 | 16.7 | 29.5 |
| Rows past the edge | 31.9 | 10.7 | 16.2 | 29.5 |
| A block a call | 30.6 | 10.5 | 15.9 | 29.5 |
| The stop | 30.4 | 10.2 | 15.4 | 29.5 |
| CDEF's block gathered for its filter | 30.2 | 10.1 | 15.2 | 28.6 |
| CDEF in NEON, and the quantizer | 28.8 | 9.1 | 13.7 | 22.2 |

## Results

aarch64, 16 cores (12 fast, 4 efficient), 16 threads, ffmpeg 9.0.2 with SVT-AV1 4.2.0, dav1d
1.5.4, under other load (load averages of 13 to 23), each cell the run of median wall time
of three:

| Clip | Asked | SVT-AV1: Mbit/s, PSNR-Y, SSIM-Y | wall (processor), peak | Pieria: Mbit/s, PSNR-Y, SSIM-Y | wall (processor), peak | Before: wall (processor), peak |
|---|---|---|---|---|---|---|
| A | 2.5 | 2.4, 32.99 dB, 0.7619 | 0.25 s (1.6), 880 MiB | 2.6, 33.66 dB, 0.7606 | 0.38 s (2.5), 247 MiB | 0.45 s (2.8), 249 MiB |
| A | 5 | 7.5, 34.74 dB, 0.7705 | 0.27 s (1.9), 916 MiB | 5.2, 34.63 dB, 0.7695 | 0.50 s (3.0), 246 MiB | 0.58 s (3.5), 250 MiB |
| A | 10 | 17.6, 34.94 dB, 0.7880 | 0.45 s (2.5), 1007 MiB | 10.3, 34.45 dB, 0.7662 | 0.72 s (4.6), 274 MiB | 0.90 s (5.5), 274 MiB |
| A | 20 | 48.5, 36.15 dB, 0.8344 | 0.49 s (3.0), 1009 MiB | 20.7, 35.15 dB, 0.7794 | 0.97 s (6.1), 277 MiB | 1.11 s (7.1), 276 MiB |
| B | 2.5 | 5.7, 37.78 dB, 0.9851 | 0.25 s (1.3), 866 MiB | 2.6, 35.08 dB, 0.9759 | 0.27 s (1.7), 242 MiB | 0.30 s (1.9), 240 MiB |
| B | 5 | 11.6, 40.23 dB, 0.9893 | 0.24 s (1.4), 877 MiB | 5.2, 37.73 dB, 0.9831 | 0.33 s (2.0), 245 MiB | 0.37 s (2.3), 247 MiB |
| B | 10 | 22.6, 44.78 dB, 0.9938 | 0.27 s (1.5), 896 MiB | 10.3, 42.08 dB, 0.9907 | 0.44 s (2.6), 255 MiB | 0.50 s (3.0), 253 MiB |
| B | 20 | 37.4, 46.71 dB, 0.9957 | 0.31 s (1.7), 883 MiB | 20.7, 48.41 dB, 0.9953 | 0.69 s (4.0), 253 MiB | 0.82 s (4.4), 253 MiB |
| C | 2.5 | 5.8, 33.59 dB, 0.9719 | 0.32 s (1.9), 1118 MiB | 2.7, 31.21 dB, 0.9468 | 0.35 s (2.1), 426 MiB | 0.39 s (2.4), 429 MiB |
| C | 5 | 12.9, 35.48 dB, 0.9784 | 0.35 s (1.9), 1121 MiB | 5.2, 32.93 dB, 0.9617 | 0.42 s (2.3), 421 MiB | 0.45 s (2.6), 423 MiB |
| C | 10 | 28.8, 40.99 dB, 0.9888 | 0.42 s (2.2), 1159 MiB | 10.3, 35.96 dB, 0.9768 | 0.47 s (2.8), 422 MiB | 0.57 s (3.3), 425 MiB |
| C | 20 | 47.7, 43.75 dB, 0.9936 | 0.51 s (2.4), 1164 MiB | 20.6, 40.88 dB, 0.9895 | 0.64 s (3.7), 431 MiB | 0.74 s (4.4), 431 MiB |

x86-64, 4 cores without AVX, 4 threads, ffmpeg 9.1 with SVT-AV1 4.3.0, dav1d 1.5.5, a load
average of 0.89 at the start, each encode once:

| Clip | Asked | SVT-AV1: Mbit/s, PSNR-Y, SSIM-Y | wall (processor), peak | Pieria: Mbit/s, PSNR-Y, SSIM-Y | wall (processor), peak | Before: wall (processor), peak |
|---|---|---|---|---|---|---|
| A | 2.5 | 2.6, 34.01 dB, 0.7621 | 2.41 s (6.9), 866 MiB | 2.6, 33.66 dB, 0.7606 | 1.99 s (6.2), 234 MiB | 2.45 s (7.6), 236 MiB |
| A | 5 | 7.3, 34.62 dB, 0.7688 | 2.85 s (7.7), 865 MiB | 5.2, 34.63 dB, 0.7695 | 2.53 s (7.7), 373 MiB | 3.09 s (9.8), 373 MiB |
| A | 10 | 15.1, 34.94 dB, 0.7836 | 3.11 s (9.0), 869 MiB | 10.3, 34.45 dB, 0.7662 | 3.63 s (11.6), 375 MiB | 4.52 s (15.0), 373 MiB |
| A | 20 | 46.8, 36.22 dB, 0.8365 | 3.83 s (10.9), 882 MiB | 20.7, 35.15 dB, 0.7794 | 4.64 s (14.5), 378 MiB | 5.85 s (19.2), 374 MiB |
| B | 2.5 | 5.6, 37.67 dB, 0.9849 | 2.18 s (5.5), 856 MiB | 2.6, 35.06 dB, 0.9757 | 1.34 s (4.1), 383 MiB | 1.56 s (4.8), 375 MiB |
| B | 5 | 11.6, 40.27 dB, 0.9894 | 2.26 s (5.6), 865 MiB | 5.2, 37.75 dB, 0.9830 | 1.58 s (4.7), 383 MiB | 1.90 s (5.8), 377 MiB |
| B | 10 | 22.0, 44.50 dB, 0.9937 | 2.24 s (5.9), 890 MiB | 10.3, 42.08 dB, 0.9908 | 2.03 s (6.3), 383 MiB | 2.48 s (8.0), 378 MiB |
| B | 20 | 37.4, 46.70 dB, 0.9957 | 2.40 s (6.4), 891 MiB | 20.7, 48.45 dB, 0.9953 | 3.20 s (9.4), 383 MiB | 3.96 s (11.9), 378 MiB |
| C | 2.5 | 5.4, 33.48 dB, 0.9712 | 2.86 s (8.4), 1111 MiB | 2.6, 31.14 dB, 0.9462 | 1.67 s (5.0), 424 MiB | 2.01 s (6.2), 424 MiB |
| C | 5 | 12.5, 35.55 dB, 0.9782 | 2.95 s (8.6), 1121 MiB | 5.2, 32.91 dB, 0.9616 | 1.78 s (5.3), 739 MiB | 2.17 s (6.7), 734 MiB |
| C | 10 | 25.7, 39.53 dB, 0.9867 | 3.09 s (9.0), 1160 MiB | 10.3, 35.96 dB, 0.9768 | 2.18 s (6.4), 739 MiB | 2.65 s (8.4), 734 MiB |
| C | 20 | 45.8, 43.59 dB, 0.9933 | 3.50 s (9.8), 1145 MiB | 20.6, 40.91 dB, 0.9895 | 2.90 s (8.8), 739 MiB | 3.82 s (11.8), 734 MiB |

| | aarch64, 16 threads | x86-64, 4 threads, glibc |
|---|---|---|
| Wall time over SVT-AV1's | 1.1 to 2.2 | 0.6 to 1.3 |
| The same before | 1.2 to 2.6 | 0.7 to 1.7 |
| Processor time over SVT-AV1's | 1.1 to 2.4 | 0.6 to 1.5 |
| The same before | 1.3 to 2.6 | 0.7 to 1.8 |
| The twelve encodes, wall (processor) | 6.18 s (37.4) | 29.5 s (90.0) |
| The same before | 7.18 s (43.1) | 36.5 s (115.3) |
| SVT-AV1's twelve | 4.13 s (23.3) | 33.7 s (93.8) |
| Peak memory, Pieria | 242 to 431 MiB | 234 to 739 MiB |
| The same before | 240 to 431 MiB | 236 to 734 MiB |
| Peak memory, SVT-AV1 | 866 to 1,164 MiB | 856 to 1,160 MiB |
| Bits at the same luma SSIM, clips A, B, C | +9.8 %, -24.4 %, -17.3 % | -0.0 %, -24.4 %, -19.1 % |

"Before" is the encoder with its buffers kept. The streams, and so the sizes and scores,
are that encoder's on both machines; every stream decoded with dav1d to the encoder's
reconstruction, and a second run wrote the same stream. On x86-64 the twelve encodes ran a
second time in 29.6 s.

## What is left

On x86-64, clip A on one thread is now the sums of absolute differences (19 %, with 3 % in
the function that calls them), the deblocking filter (15 %), the eight-tap filters (9 %),
the writing (7 %) and the fast search's own code (5 %); clip B is copies and clearing in
the C library (14 %), the deblocking filter (12 %), the writing (10 %), the sums (7 %) and
a block's trial (6 %). On aarch64, 16 threads take 1.1 to 2.2 times SVT-AV1's time where 4
on x86-64 take 0.6 to 1.3: each parallel step of a frame still starts its own threads
(`2026-12-19-av1-buffers.md`).
