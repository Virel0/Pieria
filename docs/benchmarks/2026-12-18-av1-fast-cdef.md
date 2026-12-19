# AV1 encoder preset 5: CDEF without a search, 2026-12-18

CDEF was left out of preset 5's comparison with SVT-AV1 because choosing its strengths
cost as much as the rest of a frame. Preset 5 now takes one set of strengths from the
quantizer, and CDEF filters on the frame's threads (`docs/decisions/av1-encoder.md`), so
this note measures preset 5 with the deblocking filter and CDEF, `bench/av1_speed.py
--presets 5 --tools deblock,cdef --tiles u:1:1`, as `2026-12-18-av1-speed-rule.md` lays
down, against ffmpeg's `libsvtav1` at preset 10 on the same machine, and beside the same
encoder with the deblocking filter alone, as the notes before measured it. In short: CDEF
saves 5 to 21 points of bits at the same luma SSIM on aarch64 and 5 to 17 on x86-64, for
13 % more wall time on 16 threads on aarch64 and 12 % more on 4 threads on x86-64. The
speed rule is not met: with CDEF preset 5 takes 1.4 to 2.6 times SVT-AV1's wall time on
aarch64 and 0.9 to 1.8 times on x86-64.

## Results

aarch64, 16 cores (12 fast, 4 efficient), 16 threads, ffmpeg 9.0.2 with SVT-AV1 4.2.0, dav1d
1.5.4, under other load (load averages of 13 to 30), each cell the run of median wall time
of three:

| Clip | Asked | SVT-AV1: Mbit/s, PSNR-Y, SSIM-Y | wall (processor), peak | Pieria: Mbit/s, PSNR-Y, SSIM-Y | wall (processor), peak | Without CDEF: wall (processor), peak |
|---|---|---|---|---|---|---|
| A | 2.5 | 2.4, 33.00 dB, 0.7619 | 0.24 s (1.6), 894 MiB | 2.6, 33.66 dB, 0.7606 | 0.47 s (3.0), 259 MiB | 0.42 s (2.7), 260 MiB |
| A | 5 | 7.6, 34.73 dB, 0.7706 | 0.27 s (1.8), 918 MiB | 5.2, 34.63 dB, 0.7695 | 0.62 s (3.8), 267 MiB | 0.54 s (3.5), 264 MiB |
| A | 10 | 17.5, 34.92 dB, 0.7876 | 0.37 s (2.3), 986 MiB | 10.3, 34.45 dB, 0.7662 | 0.91 s (6.0), 289 MiB | 0.80 s (5.7), 293 MiB |
| A | 20 | 48.2, 36.12 dB, 0.8338 | 0.49 s (3.0), 1005 MiB | 20.7, 35.15 dB, 0.7794 | 1.21 s (7.8), 287 MiB | 1.06 s (7.2), 281 MiB |
| B | 2.5 | 5.8, 37.93 dB, 0.9853 | 0.23 s (1.3), 864 MiB | 2.6, 35.08 dB, 0.9759 | 0.36 s (2.2), 256 MiB | 0.31 s (2.0), 257 MiB |
| B | 5 | 11.8, 40.14 dB, 0.9894 | 0.24 s (1.4), 878 MiB | 5.2, 37.73 dB, 0.9831 | 0.41 s (2.6), 256 MiB | 0.37 s (2.3), 258 MiB |
| B | 10 | 22.6, 44.75 dB, 0.9938 | 0.26 s (1.5), 891 MiB | 10.3, 42.08 dB, 0.9907 | 0.55 s (3.4), 266 MiB | 0.48 s (3.0), 271 MiB |
| B | 20 | 37.4, 46.71 dB, 0.9957 | 0.31 s (1.7), 919 MiB | 20.7, 48.41 dB, 0.9953 | 0.82 s (5.0), 264 MiB | 0.77 s (4.7), 278 MiB |
| C | 2.5 | 5.7, 33.58 dB, 0.9718 | 0.32 s (1.9), 1124 MiB | 2.7, 31.21 dB, 0.9468 | 0.44 s (2.7), 436 MiB | 0.39 s (2.4), 441 MiB |
| C | 5 | 12.9, 35.49 dB, 0.9785 | 0.34 s (2.0), 1137 MiB | 5.2, 32.93 dB, 0.9617 | 0.48 s (2.9), 438 MiB | 0.43 s (2.6), 440 MiB |
| C | 10 | 29.0, 41.04 dB, 0.9889 | 0.39 s (2.2), 1153 MiB | 10.3, 35.96 dB, 0.9768 | 0.60 s (3.8), 439 MiB | 0.52 s (3.1), 443 MiB |
| C | 20 | 47.9, 43.74 dB, 0.9937 | 0.46 s (2.5), 1163 MiB | 20.6, 40.88 dB, 0.9895 | 0.81 s (5.0), 447 MiB | 0.72 s (4.4), 451 MiB |

x86-64, 4 cores without AVX, 4 threads, ffmpeg 9.1 with SVT-AV1 4.3.0, dav1d 1.5.5, a load
average of 0.95 at the start, each encode once, builds linked against glibc as
`2026-12-18-av1-kernels.md` explains:

| Clip | Asked | SVT-AV1: Mbit/s, PSNR-Y, SSIM-Y | wall (processor), peak | Pieria: Mbit/s, PSNR-Y, SSIM-Y | wall (processor), peak | Without CDEF: wall (processor), peak |
|---|---|---|---|---|---|---|
| A | 2.5 | 2.6, 34.01 dB, 0.7621 | 2.39 s (6.9), 865 MiB | 2.6, 33.66 dB, 0.7606 | 2.87 s (8.3), 239 MiB | 2.63 s (7.8), 238 MiB |
| A | 5 | 7.4, 34.64 dB, 0.7692 | 2.82 s (7.6), 883 MiB | 5.2, 34.63 dB, 0.7695 | 3.50 s (10.4), 373 MiB | 3.30 s (9.8), 372 MiB |
| A | 10 | 15.0, 34.93 dB, 0.7835 | 3.10 s (9.0), 901 MiB | 10.3, 34.45 dB, 0.7662 | 5.00 s (15.5), 375 MiB | 4.52 s (14.3), 373 MiB |
| A | 20 | 47.1, 36.19 dB, 0.8370 | 3.82 s (10.9), 916 MiB | 20.7, 35.15 dB, 0.7794 | 6.29 s (19.7), 378 MiB | 5.62 s (17.5), 374 MiB |
| B | 2.5 | 5.7, 37.73 dB, 0.9850 | 2.20 s (5.5), 863 MiB | 2.6, 35.06 dB, 0.9757 | 2.07 s (5.6), 383 MiB | 1.91 s (5.2), 375 MiB |
| B | 5 | 11.6, 40.19 dB, 0.9893 | 2.27 s (5.6), 867 MiB | 5.2, 37.75 dB, 0.9830 | 2.37 s (6.6), 383 MiB | 2.08 s (5.9), 378 MiB |
| B | 10 | 21.8, 44.36 dB, 0.9936 | 2.16 s (5.8), 870 MiB | 10.3, 42.08 dB, 0.9908 | 3.00 s (8.7), 383 MiB | 2.59 s (7.6), 378 MiB |
| B | 20 | 37.4, 46.69 dB, 0.9957 | 2.38 s (6.4), 897 MiB | 20.7, 48.45 dB, 0.9953 | 4.37 s (12.6), 383 MiB | 3.89 s (11.3), 378 MiB |
| C | 2.5 | 5.4, 33.47 dB, 0.9713 | 2.86 s (8.4), 1134 MiB | 2.6, 31.14 dB, 0.9462 | 2.51 s (7.0), 417 MiB | 2.27 s (6.3), 416 MiB |
| C | 5 | 12.5, 35.58 dB, 0.9782 | 2.96 s (8.7), 1156 MiB | 5.2, 32.91 dB, 0.9616 | 2.66 s (7.5), 739 MiB | 2.35 s (6.7), 734 MiB |
| C | 10 | 25.5, 39.47 dB, 0.9865 | 3.11 s (9.0), 1127 MiB | 10.3, 35.96 dB, 0.9768 | 3.16 s (9.2), 739 MiB | 2.70 s (7.8), 734 MiB |
| C | 20 | 45.6, 43.54 dB, 0.9933 | 3.40 s (9.8), 1131 MiB | 20.6, 40.91 dB, 0.9895 | 4.14 s (12.4), 739 MiB | 3.56 s (10.5), 734 MiB |

| | aarch64, 16 threads | x86-64, 4 threads, glibc |
|---|---|---|
| Wall time over SVT-AV1's | 1.4 to 2.6 | 0.9 to 1.8 |
| The same without CDEF | 1.2 to 2.5 | 0.8 to 1.6 |
| Processor time over SVT-AV1's | 1.4 to 2.9 | 0.8 to 2.0 |
| The same without CDEF | 1.3 to 2.8 | 0.8 to 1.8 |
| The twelve encodes, wall (processor) | 7.68 s (48.3) | 41.9 s (123.6) |
| The same without CDEF | 6.81 s (43.8) | 37.4 s (110.8) |
| SVT-AV1's twelve | 3.92 s (23.3) | 33.5 s (93.6) |
| Peak memory, Pieria | 256 to 447 MiB | 239 to 739 MiB |
| The same without CDEF | 257 to 451 MiB | 238 to 734 MiB |
| Peak memory, SVT-AV1 | 864 to 1,163 MiB | 863 to 1,156 MiB |
| Bits at the same luma SSIM, clips A, B, C | +9.2 %, -24.9 %, -17.2 % | +0.9 %, -25.2 %, -19.1 % |
| The same without CDEF | +29.9 %, -20.3 %, -11.8 % | +17.5 %, -20.0 %, -13.5 % |

Every stream decoded with dav1d to the encoder's reconstruction, and a second run wrote the
same stream, on both machines.

## The choice against the search

60 frames of each clip, one key frame, at quantizers 60, 100, 140 and 180, four tiles, bits
at the same luma SSIM against the deblocking filter alone:

| | Clip A | Clip B | Clip C |
|---|---|---|---|
| Strengths from the quantizer | -3.3 % | -8.3 % | -6.8 % |
| Four pairs measured on every block, as before | -2.9 % | -7.5 % | -6.4 % |

20 frames at quantizer 120, four tiles, on aarch64 under other load:

| | 1 thread, user time | 16 threads, wall time |
|---|---|---|
| Clip A, deblocking alone | 1.43 s | 0.35 s |
| Clip A, CDEF measured as before | 2.11 s | 0.61 s |
| Clip A, CDEF from the quantizer | 1.54 s | 0.35 s |
| Clip B, deblocking alone | 0.50 s | 0.14 s |
| Clip B, CDEF measured as before | 1.04 s | 0.36 s |
| Clip B, CDEF from the quantizer | 0.66 s | 0.16 s |

What CDEF costs now is the filter itself: on clip B every block of luma has twelve
neighbours a sample to weigh, 4.5 ms a frame on one thread, with the direction search and
the rest under 1 ms.
