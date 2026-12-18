# AV1 encoder preset 5: superblocks searched apart, 2026-12-18

Preset 5 searched an inter frame as a wavefront, each superblock waiting for the one above
and to its right. It now searches every superblock apart from the others, on any thread, and
leaves the inter mode to the tile's writer (`docs/decisions/av1-encoder.md`). Measured as
`2026-12-18-av1-speed-rule.md` lays down, with `bench/av1_speed.py --presets 5 --tools
deblock`, against ffmpeg's `libsvtav1` at preset 10 on the same machine. In short: on 16
threads the twelve encodes take 22 to 38 % less wall time than before, with four tiles so
that writing runs on four threads; on 4 threads 2 to 15 %, on an idle machine, for a tenth
more processor time. Preset 5 still spends fewer bits than SVT-AV1 at the same luma SSIM on
all three clips, by less than before on two. The speed rule is not met: preset 5 takes 1.9
to 3.5 times SVT-AV1's wall time on aarch64 and 2.1 to 4.4 times on x86-64.

## What changed in the measurement

- The encoder is timed writing its stream alone, as ffmpeg is. `av1_speed.py` had it write
  its reconstruction too, 178 to 356 MiB a clip, which took 0.22 s of a 0.81 s encode. It
  now runs a second time, not timed, to write the reconstruction that is compared with
  dav1d's frames, and that run must write the same stream. The times here, the column
  "Before" included, are measured this way, so they are lower than those of earlier notes.
- `--tiles` passes a tiling to Pieria's encoder. The results below use `u:1:1`, two tile
  columns and two rows, so that four threads write a frame; one tile is given beside it.

## Results

aarch64, 16 cores (12 fast, 4 efficient), 16 threads, ffmpeg 9.0.2 with SVT-AV1 4.2.0, dav1d
1.5.4, under other load (load averages of 14 to 20), each encode once:

| Clip | Asked | SVT-AV1: Mbit/s, PSNR-Y, SSIM-Y | wall (processor), peak | Pieria: Mbit/s, PSNR-Y, SSIM-Y | wall (processor), peak | Before: wall (processor) | One tile: wall (processor) |
|---|---|---|---|---|---|---|---|
| A | 2.5 | 2.4, 33.00 dB, 0.7619 | 0.23 s (1.6), 874 MiB | 2.6, 33.59 dB, 0.7607 | 0.67 s (3.7), 271 MiB | 0.86 s (3.2) | 0.69 s (3.6) |
| A | 5 | 7.6, 34.76 dB, 0.7708 | 0.26 s (1.9), 912 MiB | 5.2, 34.54 dB, 0.7689 | 0.78 s (4.5), 284 MiB | 1.05 s (4.0) | 0.82 s (4.5) |
| A | 10 | 17.2, 34.94 dB, 0.7874 | 0.36 s (2.4), 942 MiB | 10.4, 34.03 dB, 0.7596 | 1.10 s (7.5), 296 MiB | 1.58 s (6.8) | 1.24 s (7.3) |
| A | 20 | 48.5, 36.15 dB, 0.8345 | 0.50 s (3.1), 1020 MiB | 20.7, 34.92 dB, 0.7750 | 1.39 s (9.2), 286 MiB | 1.95 s (8.2) | 1.66 s (9.1) |
| B | 2.5 | 5.8, 37.85 dB, 0.9852 | 0.23 s (1.3), 884 MiB | 2.6, 34.92 dB, 0.9744 | 0.54 s (2.7), 270 MiB | 0.75 s (2.3) | 0.61 s (2.6) |
| B | 5 | 11.6, 40.46 dB, 0.9894 | 0.24 s (1.4), 875 MiB | 5.2, 37.54 dB, 0.9819 | 0.60 s (3.1), 272 MiB | 0.88 s (2.6) | 0.72 s (3.0) |
| B | 10 | 22.7, 44.81 dB, 0.9939 | 0.26 s (1.5), 892 MiB | 10.3, 41.89 dB, 0.9904 | 0.79 s (4.2), 285 MiB | 1.18 s (3.6) | 0.98 s (4.2) |
| B | 20 | 37.4, 46.71 dB, 0.9957 | 0.31 s (1.7), 895 MiB | 20.7, 48.32 dB, 0.9951 | 1.09 s (6.2), 284 MiB | 1.70 s (5.2) | 1.45 s (6.1) |
| C | 2.5 | 5.8, 33.63 dB, 0.9719 | 0.31 s (1.9), 1122 MiB | 2.6, 31.07 dB, 0.9441 | 0.69 s (3.7), 447 MiB | 0.93 s (3.3) | 0.77 s (3.6) |
| C | 5 | 12.9, 35.48 dB, 0.9785 | 0.34 s (2.0), 1130 MiB | 5.2, 32.81 dB, 0.9597 | 0.65 s (3.5), 440 MiB | 1.00 s (3.1) | 0.98 s (3.9) |
| C | 10 | 28.8, 41.03 dB, 0.9889 | 0.38 s (2.2), 1147 MiB | 10.3, 35.79 dB, 0.9752 | 0.76 s (4.2), 448 MiB | 1.21 s (3.6) | 1.13 s (4.5) |
| C | 20 | 48.0, 43.75 dB, 0.9937 | 0.44 s (2.5), 1159 MiB | 20.6, 40.84 dB, 0.9892 | 1.04 s (6.1), 461 MiB | 1.69 s (5.3) | 2.24 s (7.4) |

x86-64, 4 cores without AVX, 4 threads, ffmpeg 9.1 with SVT-AV1 4.3.0, dav1d 1.5.5, idle,
each encode once:

| Clip | Asked | SVT-AV1: Mbit/s, PSNR-Y, SSIM-Y | wall (processor), peak | Pieria: Mbit/s, PSNR-Y, SSIM-Y | wall (processor), peak | Before: wall (processor) | One tile: wall (processor) |
|---|---|---|---|---|---|---|---|
| A | 2.5 | 2.6, 34.01 dB, 0.7621 | 2.38 s (6.9), 856 MiB | 2.6, 33.59 dB, 0.7607 | 6.09 s (16.5), 227 MiB | 6.44 s (15.4) | 6.15 s (16.6) |
| A | 5 | 7.4, 34.64 dB, 0.7691 | 2.72 s (7.6), 862 MiB | 5.2, 34.54 dB, 0.7689 | 7.23 s (20.2), 373 MiB | 7.71 s (18.8) | 7.38 s (20.2) |
| A | 10 | 15.1, 34.90 dB, 0.7834 | 3.07 s (8.9), 874 MiB | 10.4, 34.03 dB, 0.7596 | 11.00 s (33.1), 375 MiB | 12.88 s (33.2) | 11.51 s (33.1) |
| A | 20 | 47.1, 36.20 dB, 0.8370 | 3.80 s (10.9), 903 MiB | 20.7, 34.92 dB, 0.7750 | 13.65 s (41.1), 378 MiB | 16.02 s (41.0) | 14.32 s (40.7) |
| B | 2.5 | 6.0, 37.97 dB, 0.9855 | 2.22 s (5.6), 857 MiB | 2.6, 34.94 dB, 0.9748 | 4.89 s (12.0), 383 MiB | 5.16 s (10.8) | 4.96 s (11.9) |
| B | 5 | 11.8, 40.18 dB, 0.9895 | 2.28 s (5.6), 872 MiB | 5.2, 37.49 dB, 0.9818 | 5.52 s (14.1), 383 MiB | 5.80 s (12.1) | 5.73 s (13.8) |
| B | 10 | 22.3, 44.57 dB, 0.9937 | 2.20 s (5.8), 891 MiB | 10.3, 41.88 dB, 0.9903 | 7.33 s (19.9), 383 MiB | 7.80 s (17.1) | 7.75 s (19.8) |
| B | 20 | 37.6, 46.70 dB, 0.9957 | 2.41 s (6.5), 880 MiB | 20.7, 48.34 dB, 0.9951 | 10.72 s (29.7), 383 MiB | 10.97 s (25.1) | 11.52 s (29.8) |
| C | 2.5 | 5.4, 33.48 dB, 0.9712 | 2.87 s (8.4), 1136 MiB | 2.6, 31.05 dB, 0.9437 | 6.26 s (16.5), 407 MiB | 7.12 s (15.4) | 6.57 s (16.6) |
| C | 5 | 12.4, 35.52 dB, 0.9781 | 2.95 s (8.6), 1146 MiB | 5.2, 32.81 dB, 0.9599 | 6.08 s (16.1), 739 MiB | 7.03 s (14.4) | 6.53 s (16.1) |
| C | 10 | 25.5, 39.48 dB, 0.9866 | 3.22 s (9.1), 1145 MiB | 10.3, 35.79 dB, 0.9753 | 7.12 s (19.5), 739 MiB | 8.09 s (16.8) | 7.59 s (19.4) |
| C | 20 | 45.8, 43.59 dB, 0.9933 | 3.39 s (9.8), 1063 MiB | 20.6, 40.82 dB, 0.9892 | 10.16 s (29.0), 739 MiB | 11.07 s (24.5) | 10.91 s (28.9) |

| | aarch64, 16 threads | x86-64, 4 threads |
|---|---|---|
| Wall time over SVT-AV1's, four tiles | 1.9 to 3.5 | 2.1 to 4.4 |
| The same with one tile | 2.5 to 5.1 | 2.2 to 4.8 |
| The same before | 2.9 to 5.5 | 2.3 to 4.6 |
| Processor time over SVT-AV1's, four tiles | 1.8 to 3.6 | 1.9 to 4.6 |
| The same before | 1.6 to 3.0 | 1.7 to 3.9 |
| Peak memory, Pieria | 270 to 461 MiB | 227 to 739 MiB |
| Peak memory, SVT-AV1 | 874 to 1,159 MiB | 856 to 1,146 MiB |
| Bits at the same luma SSIM, clips A, B, C, four tiles | -0.6 %, -20.8 %, -11.8 % | -9.9 %, -20.9 %, -14.0 % |
| The same with one tile | -1.7 %, -21.4 %, -11.8 % | -10.9 %, -22.1 %, -14.7 % |
| The same before | -0.2 %, -26.4 %, -19.6 % | -9.8 %, -26.6 %, -22.1 % |

On aarch64 the processor time rises by a seventh while the wall time falls: the work that
ran on a few threads at a time now runs on all sixteen, the four efficient cores among
them, and threads start three times a frame instead of once. On x86-64 the twelve encodes
took 96.0 s of wall time and 267.7 s of processor time, against 106.1 s and 244.5 s before.

## Where a frame's time goes now

An inter frame of clip B at quantizer 120, 60 frames, on aarch64 under other load, from
timers put around each step for this note and taken out again:

| | 1 thread | 16 threads | 16 threads, four tiles |
|---|---|---|---|
| Copying the picture in | 1.2 ms | 1.2 ms | 1.2 ms |
| Search | 20.7 ms | 3.9 ms | 3.9 ms |
| Deblocking filter | 5.5 ms | 2.2 ms | 2.2 ms |
| Writing | 3.8 ms | 3.9 ms | 1.5 ms |
| The key frame, once | 297 ms | 76 ms | 65 ms |

The wavefront searched the same frame in 9.3 ms on 16 threads
(`2026-12-18-av1-encoder-copies.md`). Of the 3.9 ms, about 0.5 ms is the coarse search and
0.8 ms puts the superblocks' samples into the frame on one thread.

## What limits it now

- The steps that still run on one thread: copying the picture in, putting the searched
  superblocks into the frame, part of the filter, and each tile's writing. With four tiles
  an inter frame takes about 9 ms on 16 threads, where SVT-AV1 takes about 4 ms a frame
  over a whole encode.
- Threads start for every step of every frame, three times in the search alone.
- The key frame is still preset 4's search: 65 to 146 ms on 16 threads, as much as 7 to 15
  inter frames.
- The neighbours' vectors across superblock edges, which the search no longer reads, cost
  5 to 8 points of the bits saved against SVT-AV1 on clips B and C.
