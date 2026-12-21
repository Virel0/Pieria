# AV1 encoder: the wavefront's rows a tile at a time, 2026-12-19

A profile of preset 5 at 20 Mbit/s on four threads (every thread's stack sampled every few
milliseconds, with the step of the frame the calling thread was in) showed where the
threads stood idle. On the clip with the most blocks tried again as intra blocks (clip B),
that second pass took a quarter of the wall time, with one thread at work in 62 of its 155
samples and two in 79. The pass is a wavefront: a superblock row waits for the row above it
in its tile. Threads took the rows in the order of the list, a tile's rows one after
another, so four threads worked on four rows of one tile, three of them waiting for the row
above, while the other tiles' rows, which wait for nothing, stood untaken.

Threads now take every tile's first row, then every tile's second, and so on
(`docs/decisions/av1-encoder.md`). A row still follows the row before it in its tile, so
one thread alone goes through them in an order it can finish. Every stream is the same byte
for byte. After the change the same pass has two threads at work in 23 of its 80 samples
and three in 48.

The same change removes clears the forward and inverse transforms never needed: a trial's
working vectors were set to zero before transforms that write every value of them. That
saved 0.1 to 0.4 % of the instructions of a one-thread encode and no wall time that could be
measured.

## Results

Measured as `2026-12-18-av1-speed-rule.md` lays down, with `bench/av1_speed.py --presets 5
--tools deblock,cdef --tiles u:1:1`, 60 frames of 1080p, against ffmpeg's `libsvtav1` at
preset 10 on the same machine.

x86-64, 4 cores without AVX, 4 threads, the build linked against glibc, the 10 and
20 Mbit/s encodes eight times each, before and after in turn:

| Clip | Asked, Mbit/s | Before: median (least) wall, s | After | Saved (medians) | Processor s before, after | Peak MiB before, after |
|---|---|---|---|---|---|---|
| A | 10 | 4.06 (4.03) | 4.03 (3.99) | 0.9 % | 12.8, 12.8 | 252, 252 |
| A | 20 | 5.43 (5.40) | 5.38 (5.35) | 1.0 % | 16.8, 16.7 | 252, 253 |
| B | 10 | 2.02 (2.01) | 1.99 (1.98) | 1.5 % | 6.1, 6.1 | 246, 246 |
| B | 20 | 3.24 (3.24) | 3.03 (3.01) | 6.5 % | 9.5, 9.4 | 246, 246 |
| C | 10 | 2.10 (2.10) | 2.10 (2.09) | 0.2 % | 6.1, 6.1 | 415, 418 |
| C | 20 | 2.91 (2.90) | 2.84 (2.84) | 2.4 % | 8.6, 8.6 | 425, 425 |

The six take 19.76 s before and 19.36 s after by their medians, 2.0 % less. The whole
table, each encode once, a load average of 0.02 at the start (ffmpeg 9.1 with SVT-AV1,
dav1d 1.5.5):

| Clip | Asked | SVT-AV1: Mbit/s, PSNR-Y, SSIM-Y | wall (processor), peak | Pieria: Mbit/s, PSNR-Y, SSIM-Y | wall (processor), peak | Before: wall (processor), peak |
|---|---|---|---|---|---|---|
| A | 2.5 | 2.6, 34.01 dB, 0.7621 | 2.38 s (6.9), 881 MiB | 2.6, 33.70 dB, 0.7601 | 2.12 s (6.7), 237 MiB | 2.12 s (6.7), 237 MiB |
| A | 5 | 7.4, 34.63 dB, 0.7690 | 2.78 s (7.7), 866 MiB | 5.2, 34.66 dB, 0.7698 | 2.60 s (8.0), 373 MiB | 2.61 s (8.0), 373 MiB |
| A | 10 | 15.0, 34.92 dB, 0.7835 | 3.07 s (8.9), 873 MiB | 10.3, 35.20 dB, 0.7752 | 4.05 s (13.0), 375 MiB | 4.07 s (13.0), 373 MiB |
| A | 20 | 47.0, 36.22 dB, 0.8367 | 3.85 s (10.9), 913 MiB | 20.6, 35.65 dB, 0.7850 | 5.40 s (17.1), 378 MiB | 5.46 s (17.0), 374 MiB |
| B | 2.5 | 5.8, 37.83 dB, 0.9853 | 2.19 s (5.5), 861 MiB | 2.6, 34.89 dB, 0.9739 | 1.35 s (4.1), 383 MiB | 1.36 s (4.2), 375 MiB |
| B | 5 | 11.9, 40.33 dB, 0.9895 | 2.23 s (5.7), 887 MiB | 5.2, 37.76 dB, 0.9831 | 1.54 s (4.7), 383 MiB | 1.53 s (4.7), 378 MiB |
| B | 10 | 22.0, 44.55 dB, 0.9937 | 2.16 s (5.8), 864 MiB | 10.3, 42.16 dB, 0.9907 | 2.01 s (6.3), 383 MiB | 2.02 s (6.3), 378 MiB |
| B | 20 | 37.7, 46.71 dB, 0.9957 | 2.39 s (6.5), 900 MiB | 20.7, 48.51 dB, 0.9954 | 3.02 s (9.6), 383 MiB | 3.24 s (9.7), 378 MiB |
| C | 2.5 | 5.4, 33.48 dB, 0.9713 | 2.85 s (8.4), 1145 MiB | 2.6, 31.10 dB, 0.9415 | 1.70 s (5.2), 424 MiB | 1.73 s (5.2), 423 MiB |
| C | 5 | 12.5, 35.56 dB, 0.9782 | 2.96 s (8.7), 1134 MiB | 5.2, 32.88 dB, 0.9608 | 1.77 s (5.3), 739 MiB | 1.78 s (5.3), 734 MiB |
| C | 10 | 25.4, 39.45 dB, 0.9865 | 3.09 s (9.0), 1150 MiB | 10.3, 36.00 dB, 0.9770 | 2.10 s (6.4), 739 MiB | 2.11 s (6.4), 734 MiB |
| C | 20 | 46.0, 43.58 dB, 0.9933 | 3.41 s (9.8), 1140 MiB | 20.6, 41.14 dB, 0.9899 | 2.85 s (8.8), 739 MiB | 2.92 s (8.8), 734 MiB |

aarch64, 16 cores (12 fast, 4 efficient), 16 threads, ffmpeg 9.0.2 with SVT-AV1, dav1d
1.5.4, under other load (load averages of 8 to 11), each cell the run of median wall time
of three:

| Clip | Asked | SVT-AV1: Mbit/s, PSNR-Y, SSIM-Y | wall (processor), peak | Pieria: Mbit/s, PSNR-Y, SSIM-Y | wall (processor), peak | Before: wall (processor), peak |
|---|---|---|---|---|---|---|
| A | 2.5 | 2.4, 32.99 dB, 0.7618 | 0.23 s (1.6), 866 MiB | 2.6, 33.70 dB, 0.7601 | 0.39 s (2.7), 247 MiB | 0.39 s (2.7), 246 MiB |
| A | 5 | 7.4, 34.73 dB, 0.7704 | 0.28 s (1.9), 920 MiB | 5.2, 34.66 dB, 0.7698 | 0.50 s (3.3), 248 MiB | 0.50 s (3.3), 251 MiB |
| A | 10 | 17.2, 34.92 dB, 0.7873 | 0.36 s (2.4), 955 MiB | 10.3, 35.20 dB, 0.7752 | 0.80 s (5.4), 272 MiB | 0.76 s (5.4), 267 MiB |
| A | 20 | 49.1, 36.18 dB, 0.8361 | 0.49 s (2.9), 1026 MiB | 20.6, 35.65 dB, 0.7850 | 1.05 s (7.0), 267 MiB | 1.06 s (6.9), 266 MiB |
| B | 2.5 | 5.7, 37.76 dB, 0.9850 | 0.24 s (1.3), 864 MiB | 2.6, 34.87 dB, 0.9739 | 0.29 s (1.8), 243 MiB | 0.30 s (1.8), 242 MiB |
| B | 5 | 11.7, 40.13 dB, 0.9894 | 0.24 s (1.4), 873 MiB | 5.2, 37.76 dB, 0.9831 | 0.33 s (2.1), 244 MiB | 0.36 s (2.1), 244 MiB |
| B | 10 | 23.0, 44.95 dB, 0.9940 | 0.26 s (1.5), 895 MiB | 10.3, 42.18 dB, 0.9907 | 0.42 s (2.7), 254 MiB | 0.45 s (2.8), 253 MiB |
| B | 20 | 37.4, 46.71 dB, 0.9957 | 0.30 s (1.7), 895 MiB | 20.7, 48.50 dB, 0.9953 | 0.68 s (4.2), 255 MiB | 0.70 s (4.1), 251 MiB |
| C | 2.5 | 5.7, 33.60 dB, 0.9719 | 0.31 s (1.9), 1135 MiB | 2.6, 31.13 dB, 0.9421 | 0.35 s (2.2), 430 MiB | 0.36 s (2.2), 430 MiB |
| C | 5 | 12.7, 35.49 dB, 0.9784 | 0.34 s (2.0), 1133 MiB | 5.1, 32.87 dB, 0.9608 | 0.38 s (2.3), 424 MiB | 0.39 s (2.3), 423 MiB |
| C | 10 | 28.7, 40.97 dB, 0.9888 | 0.40 s (2.2), 1167 MiB | 10.3, 35.97 dB, 0.9768 | 0.46 s (2.8), 425 MiB | 0.47 s (2.8), 424 MiB |
| C | 20 | 47.7, 43.75 dB, 0.9936 | 0.45 s (2.5), 1163 MiB | 20.6, 41.16 dB, 0.9899 | 0.64 s (3.8), 432 MiB | 0.65 s (3.8), 433 MiB |

| | aarch64, 16 threads | x86-64, 4 threads, glibc |
|---|---|---|
| Wall time over SVT-AV1's | 1.1 to 2.3 | 0.6 to 1.4 |
| The same before | 1.1 to 2.3 | 0.6 to 1.4 |
| Encodes of the twelve under SVT-AV1's wall time | 0 | 9 |
| The twelve encodes, wall (processor) | 6.29 s (40.2) | 30.51 s (95.2), again 30.38 s |
| The same before | 6.39 s (40.1) | 30.95 s (95.2) |
| SVT-AV1's twelve | 3.90 s (23.3) | 33.36 s (93.7) |
| Peak memory, Pieria | 243 to 432 MiB | 237 to 739 MiB |
| The same before | 242 to 433 MiB | 237 to 734 MiB |
| Peak memory, SVT-AV1 | 864 to 1,167 MiB | 861 to 1,150 MiB |
| Bits at the same luma SSIM, clips A, B, C | -2.6 %, -24.6 %, -18.6 % | -8.2 %, -24.9 %, -21.2 % |

The streams, and so the sizes and scores, are those of the encoder before on both
machines; every stream decoded with dav1d to the encoder's reconstruction, and a second run
wrote the same stream. On x86-64, 20 frames of each clip at 10 Mbit/s wrote one stream on 1,
2, 3, 4 and 16 threads. The speed rule is not met: on x86-64 clip A at 10 and 20 Mbit/s and
clip B at 20 Mbit/s take 1.3 to 1.4 times SVT-AV1's wall time, and on aarch64 every encode
takes more.

## What the profile leaves

Shares of the wall time of 20 frames at 20 Mbit/s on four threads on x86-64 after the
change, by the step the calling thread was in, with how many threads were at work (the
builds profiled, before and after, also held the deblocking filter of #472):

| Step | Clip A | Threads at work | Clip B | Threads at work |
|---|---|---|---|---|
| Inter frames' search | 64.5 % | four in 510 samples of 544 | 49.7 % | four in 229 of 259 |
| Blocks tried again as intra | 3.2 % | one in 20 of 27 | 15.4 % | three in 48 of 80 |
| Writing the tiles | 12.5 % | one in 56 of 105 | 11.9 % | two in 24 of 62 |
| The key frame's search | 6.0 % | four in 48 of 51 | 7.3 % | four in 34 of 38 |
| Deblocking and CDEF | 6.6 % | | 6.3 % | |
| Between the steps, one thread | 4.7 % | | 6.5 % | |

- **Writing** is one thread a tile, and the four tiles of these clips take unequal times:
  the largest tile's writer works alone for half of the step on clip A.
- **Between the steps** the calling thread copies the reconstruction out for the caller
  and frees the frame's blocks. An encode that skipped the copy took 2.2 to 2.7 % less wall
  time; copying it on every thread took no less, the time being the new pages'.
