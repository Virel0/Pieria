# AV1 encoder preset 5: a target bit rate on noise, 2026-12-19

Clip A of the speed comparison (`2026-12-18-av1-speed-rule.md`), a test pattern under
noise, was the one clip where preset 5 needed more bits than SVT-AV1 preset 10 for the same
luma SSIM, and it scored lower at 10 Mbit/s than at 5. The fast key frame search was
suspected; the cause is the rate controller, which takes a frame's bits to fall as one over
the quantizer's step. Noise falls far faster. Preset 5 now has a steep controller
(`docs/decisions/av1-encoder.md`); presets 0 to 4 keep theirs and their streams, and no
stream at a constant quantizer changes. In short: bits at the same luma SSIM against
SVT-AV1 go from +9.6 % to -2.4 % on clip A on aarch64 and from -0.3 % to -8.8 % on x86-64,
with clips B and C level or 2 points better; the twelve encodes take 4 % more wall time on
aarch64 and 6 % more on x86-64, nearly all of it clip A at 10 and 20 Mbit/s, whose frames
now carry the bits they were given.

## What went wrong

Each frame's quantizer and size in kilobytes, 60 frames of clip A from quantizer 120, the
key frame first:

| Target | Before | After |
|---|---|---|
| 2.5 Mbit/s | 120: 59, 144: 19, 168: 4, then 178: 3 and 154: 16 in turn to the end | 120: 59, 144: 19, 168: 4, 173: 4, 165: 6, 159: 12, then 162 or 163: 8 to 10 |
| 10 Mbit/s | 48: 580, 72: 444, 96: 65, 120: 38, 144: 24, 168: 5, 192: 2, then 168: 5 and 152: 17 in turn for 18 frames, back to 115: 39 by frame 50 | 85: 257, 109: 48, 133: 30, 137: 28, then down to 118: 38 by frame 12 |
| 20 Mbit/s | 21: 981, 45: 707, 69: 490, 93: 73, down to 165: 7, 145: 20 for 15 frames, back to 77: 79 by frame 48 | 58: 480, 82: 148, 106: 53, 117: 43, then down to 79: 80 by frame 16 |

- **The key frame coded again.** At 10 Mbit/s the key frame's aim is 164 kilobytes. At the
  starting quantizer it took 59, under half, so it was coded again at the quantizer the
  model gave for 164: a step 2.8 times finer, where it took 580. Between those two points
  the bits fell as the step to the power 2.2, not 1. The frames after paid the 416
  kilobytes back.
- **The quantizer in turn.** At 2.5 Mbit/s an inter frame takes 3 kilobytes at quantizer
  178 and 16 at 154, a fall as about the fifth power of the step. The model, moving
  halfway to each measurement, overshot each way on every frame, by the most a quantizer
  may move.

The steep controller codes a key frame again finer as if its bits fell as the square of
the step, takes inter frames to be half as hard as key frames before the first, and moves
the step by the model's ratio to one over the power the last frames' bits fell as, measured
whenever the step moved by a twentieth or more.

## Results

As the speed rule lays down, `bench/av1_speed.py --presets 5 --tools deblock,cdef --tiles
u:1:1`, against ffmpeg's `libsvtav1` at preset 10 on the same machine, x86-64 builds linked
against glibc. "Before" is the encoder with its buffers kept (`2026-12-19-av1-buffers.md`).

aarch64, 16 cores (12 fast, 4 efficient), 16 threads, ffmpeg 9.0.2 with SVT-AV1 4.2.0, dav1d
1.5.4, under other load (load averages of 14 to 60, so the times are rough), each cell the
run of median wall time of three:

| Clip | Asked | SVT-AV1: Mbit/s, PSNR-Y, SSIM-Y | wall (processor), peak | Pieria: Mbit/s, PSNR-Y, SSIM-Y | wall (processor), peak | Before: wall (processor), peak |
|---|---|---|---|---|---|---|
| A | 2.5 | 2.4, 32.97 dB, 0.7619 | 0.26 s (1.6), 880 MiB | 2.6, 33.70 dB, 0.7601 | 0.47 s (3.1), 248 MiB | 0.51 s (2.9), 248 MiB |
| A | 5 | 7.7, 34.76 dB, 0.7708 | 0.27 s (1.9), 931 MiB | 5.2, 34.66 dB, 0.7698 | 0.57 s (3.6), 250 MiB | 0.58 s (3.6), 249 MiB |
| A | 10 | 17.7, 34.97 dB, 0.7882 | 0.36 s (2.4), 974 MiB | 10.3, 35.20 dB, 0.7752 | 0.92 s (6.0), 269 MiB | 0.85 s (5.3), 277 MiB |
| A | 20 | 48.5, 36.12 dB, 0.8345 | 0.49 s (3.0), 1046 MiB | 20.6, 35.65 dB, 0.7850 | 1.31 s (8.0), 271 MiB | 1.11 s (7.1), 272 MiB |
| B | 2.5 | 5.8, 37.83 dB, 0.9852 | 0.24 s (1.3), 858 MiB | 2.6, 34.87 dB, 0.9739 | 0.30 s (1.9), 243 MiB | 0.32 s (1.8), 244 MiB |
| B | 5 | 11.8, 40.18 dB, 0.9894 | 0.23 s (1.4), 875 MiB | 5.2, 37.76 dB, 0.9831 | 0.35 s (2.3), 244 MiB | 0.35 s (2.2), 242 MiB |
| B | 10 | 22.5, 44.63 dB, 0.9937 | 0.26 s (1.5), 886 MiB | 10.3, 42.18 dB, 0.9907 | 0.47 s (3.0), 252 MiB | 0.47 s (3.0), 252 MiB |
| B | 20 | 37.3, 46.70 dB, 0.9957 | 0.30 s (1.7), 903 MiB | 20.7, 48.50 dB, 0.9953 | 0.76 s (4.6), 253 MiB | 0.74 s (4.6), 257 MiB |
| C | 2.5 | 5.8, 33.62 dB, 0.9720 | 0.31 s (1.9), 1131 MiB | 2.6, 31.13 dB, 0.9421 | 0.39 s (2.4), 427 MiB | 0.39 s (2.3), 431 MiB |
| C | 5 | 12.9, 35.50 dB, 0.9785 | 0.33 s (2.0), 1130 MiB | 5.1, 32.87 dB, 0.9608 | 0.41 s (2.6), 421 MiB | 0.41 s (2.6), 427 MiB |
| C | 10 | 28.6, 40.96 dB, 0.9888 | 0.40 s (2.2), 1137 MiB | 10.3, 35.97 dB, 0.9768 | 0.52 s (3.2), 424 MiB | 0.57 s (3.3), 430 MiB |
| C | 20 | 48.0, 43.73 dB, 0.9937 | 0.74 s (3.1), 1181 MiB | 20.6, 41.16 dB, 0.9899 | 0.96 s (4.9), 434 MiB | 0.86 s (4.7), 436 MiB |

x86-64, 4 cores without AVX, 4 threads, ffmpeg 9.1 with SVT-AV1 4.3.0, dav1d 1.5.5, a load
average of 0.87 at the start, each encode once:

| Clip | Asked | SVT-AV1: Mbit/s, PSNR-Y, SSIM-Y | wall (processor), peak | Pieria: Mbit/s, PSNR-Y, SSIM-Y | wall (processor), peak | Before: wall (processor), peak |
|---|---|---|---|---|---|---|
| A | 2.5 | 2.6, 34.01 dB, 0.7621 | 2.38 s (6.9), 858 MiB | 2.6, 33.70 dB, 0.7601 | 2.56 s (8.4), 236 MiB | 2.41 s (7.7), 236 MiB |
| A | 5 | 7.2, 34.61 dB, 0.7687 | 2.82 s (7.6), 881 MiB | 5.2, 34.66 dB, 0.7698 | 3.15 s (10.2), 373 MiB | 3.08 s (9.8), 373 MiB |
| A | 10 | 15.1, 34.93 dB, 0.7835 | 3.09 s (8.9), 878 MiB | 10.3, 35.20 dB, 0.7752 | 5.19 s (17.2), 376 MiB | 4.45 s (15.0), 373 MiB |
| A | 20 | 47.1, 36.19 dB, 0.8370 | 3.81 s (11.0), 913 MiB | 20.6, 35.65 dB, 0.7850 | 6.84 s (22.3), 378 MiB | 5.80 s (19.2), 374 MiB |
| B | 2.5 | 5.7, 37.76 dB, 0.9850 | 2.20 s (5.6), 867 MiB | 2.6, 34.89 dB, 0.9739 | 1.57 s (4.9), 383 MiB | 1.55 s (4.8), 375 MiB |
| B | 5 | 11.7, 40.39 dB, 0.9895 | 2.28 s (5.6), 861 MiB | 5.2, 37.76 dB, 0.9831 | 1.85 s (5.8), 383 MiB | 1.85 s (5.8), 378 MiB |
| B | 10 | 22.7, 44.81 dB, 0.9939 | 2.18 s (5.8), 863 MiB | 10.3, 42.16 dB, 0.9907 | 2.51 s (8.0), 383 MiB | 2.52 s (8.0), 378 MiB |
| B | 20 | 37.3, 46.71 dB, 0.9957 | 2.40 s (6.4), 908 MiB | 20.7, 48.51 dB, 0.9954 | 3.99 s (12.2), 383 MiB | 3.92 s (11.9), 378 MiB |
| C | 2.5 | 5.4, 33.49 dB, 0.9713 | 2.90 s (8.4), 1166 MiB | 2.6, 31.10 dB, 0.9415 | 2.08 s (6.4), 423 MiB | 2.04 s (6.2), 424 MiB |
| C | 5 | 12.6, 35.61 dB, 0.9784 | 2.94 s (8.6), 1191 MiB | 5.2, 32.88 dB, 0.9608 | 2.17 s (6.8), 739 MiB | 2.17 s (6.7), 734 MiB |
| C | 10 | 25.6, 39.52 dB, 0.9866 | 3.14 s (9.0), 1159 MiB | 10.3, 36.00 dB, 0.9770 | 2.65 s (8.4), 739 MiB | 2.70 s (8.4), 734 MiB |
| C | 20 | 45.8, 43.56 dB, 0.9933 | 3.41 s (9.8), 1123 MiB | 20.6, 41.14 dB, 0.9899 | 3.74 s (11.8), 739 MiB | 3.68 s (11.7), 734 MiB |

| | aarch64, 16 threads | x86-64, 4 threads, glibc |
|---|---|---|
| Bits at the same luma SSIM, clips A, B, C | -2.4 %, -25.5 %, -18.7 % | -8.8 %, -23.8 %, -20.9 % |
| The same before | +9.6 %, -25.1 %, -17.0 % | -0.3 %, -23.7 %, -18.9 % |
| The twelve encodes, wall (processor) | 7.43 s (45.7) | 38.3 s (122.3) |
| The same before | 7.16 s (43.5) | 36.2 s (115.3) |
| SVT-AV1's twelve | 4.19 s (23.9) | 33.6 s (93.6) |
| Wall time over SVT-AV1's | 1.2 to 2.7 | 0.7 to 1.8 |
| The same before | 1.2 to 2.5 | 0.7 to 1.6 |
| Peak memory, Pieria | 243 to 434 MiB | 236 to 739 MiB |
| The same before | 242 to 436 MiB | 236 to 734 MiB |
| Peak memory, SVT-AV1 | 858 to 1,181 MiB | 858 to 1,191 MiB |

Clip A's luma SSIM at the four targets was 0.7606, 0.7695, 0.7662 and 0.7794 and is
0.7601, 0.7698, 0.7752 and 0.7850: it rises with the rate again. Every stream decoded with
dav1d to the encoder's reconstruction, and a second run wrote the same stream; on x86-64
the twelve ran a second time in 38.5 s.

## What it costs

On x86-64 clip A takes 5.19 s at 10 Mbit/s where it took 4.45, and 6.84 s at 20 where it
took 5.80; its other two encodes and clips B and C are within 7 % either way. Before, most
of clip A's frames at those rates were coded at coarse quantizers with little residual,
which is quick; now they are coded at the quantizer their share of the bits allows. Five
of the twelve encodes on x86-64 take less than SVT-AV1's, as before.

## What is left

- Clips B and C lose 0.002 to 0.005 of luma SSIM at 2.5 Mbit/s, where the old controller
  also took turns between two quantizers and a frame coded finely every other frame was a
  better reference for the next. Over the four rates they are level or better.
- The key frame is still coded twice when its first size misses by half or twice, and the
  first quantizer is the caller's whatever the rate.
- At 20 Mbit/s the second frame of clip A still takes 148 kilobytes against a share of 82.
