# VC-1 on the processor against ffmpeg, one thread and three, 2026-12-30

`pieria-vc1` now takes no longer than ffmpeg on one thread, and about half as long or less on its
default three where a stream has B pictures, with a fifth to under half of ffmpeg's memory on
a low-power x86-64 processor. Before, one thread took about twice ffmpeg's time
(`2026-12-30-vc1-cpu.md`). `black-frames` and `trickplay` leave out what they don't look at.
Every decoded sample is the same as before.

## Method

The streams are those of `2026-12-30-vc1-cpu.md` and three more the same writer made: 1280 × 720,
148 pictures of random content at 40 to 50 kB each, coded as progressive pictures, interlaced
frames and field pictures of the Advanced profile (two B pictures between anchors), as the Main
profile (likewise) and as the Simple profile (no B pictures). The arm64 processor also decoded an
interlaced 1920 × 1080 stream of 725 frames and a Main and a Simple profile stream of 595 small
pictures, all from other encoders.

Commands took turns; the tables give the shortest wall time and that run's peak memory, of five
runs on the x86-64 processor (load under 1) and of three on the arm64 one, which was busy with
other work. Every program hands each frame on to `/dev/null`.
ffmpeg decodes VC-1 on one thread whatever it is given. Both give the same pictures for the written
streams but the one of field pictures, whose pictures here are those from before these changes
(`docs/observations/vc1-cpu-decode.md` has where ffmpeg decodes such streams otherwise).

## A low-power x86-64 processor

Four cores, SSE4.2 and no AVX, ffmpeg 9.1, glibc builds.

The decoder alone, on one thread (ffmpeg with `-threads 1`):

| | Pieria | ffmpeg |
|---|---|---|
| Advanced, progressive | 0.71 s, 14 MB | 0.74 s, 70 MB |
| Advanced, interlaced frames | 0.96 s, 14 MB | 1.02 s, 70 MB |
| Advanced, field pictures | 0.93 s, 19 MB | 0.96 s, 70 MB |
| Main | 0.70 s, 14 MB | 0.70 s, 73 MB |
| Simple | 0.52 s, 15 MB | 0.53 s, 70 MB |

`gpu-decode --api cpu`, three threads, from Matroska:

| | Before | After | ffmpeg |
|---|---|---|---|
| Advanced, progressive | 0.58 s, 26 MB | 0.33 s, 24 MB | 0.75 s, 70 MB |
| Advanced, interlaced frames | 0.90 s, 25 MB | 0.40 s, 24 MB | 1.03 s, 71 MB |
| Advanced, field pictures | | 0.42 s, 31 MB | 0.99 s, 71 MB |
| Main | 0.57 s, 24 MB | 0.31 s, 23 MB | 0.72 s, 73 MB |
| Simple | 0.88 s, 17 MB | 0.53 s, 17 MB | 0.54 s, 69 MB |

`black-frames --api cpu`, against `-vf fps=1,scale=320:-2,blackframe -f null -`. Files that give
frames their times in decoding order keep more B pictures from being left out:

| | Before | After | ffmpeg |
|---|---|---|---|
| Progressive, three threads | 0.58 s, 26 MB | 0.23 s, 22 MB | 0.70 s, 67 MB |
| Progressive, one thread | 1.42 s, 23 MB | 0.24 s, 19 MB | 0.70 s, 67 MB |
| Interlaced frames, three threads | 0.90 s, 25 MB | 0.26 s, 22 MB | 0.97 s, 66 MB |
| Interlaced frames, one thread | 2.32 s, 23 MB | 0.27 s, 18 MB | 0.97 s, 66 MB |
| Progressive, times in decoding order, one thread | 1.42 s, 23 MB | 0.56 s, 19 MB | 0.70 s, 66 MB |
| Interlaced frames, likewise | 2.32 s, 23 MB | 0.75 s, 19 MB | 0.97 s, 66 MB |

## An arm64 processor

ffmpeg 9.0.2. The decoder alone, on one thread:

| | Before | After | ffmpeg |
|---|---|---|---|
| Advanced, 1080 lines interlaced, 725 frames | 7.34 s | 2.61 s | 4.22 s |
| Advanced, progressive | 0.48 s | 0.24 s | 0.32 s |
| Advanced, interlaced frames | 0.79 s | 0.33 s | 0.50 s |
| Advanced, field pictures | 0.60 s | 0.32 s | 0.43 s |
| Main, 595 pictures | 0.28 s | 0.12 s | 0.18 s |
| Simple, 595 pictures | 0.16 s | 0.06 s | 0.12 s |

The commands, with their default three threads:

| | Before | After | ffmpeg |
|---|---|---|---|
| `gpu-decode`, 1080 lines interlaced | 2.64 s, 44 MB | 1.12 s, 31 MB | 3.38 s, 55 MB |
| `black-frames`, the same from a transport stream | 2.68 s, 46 MB | 0.97 s, 37 MB | 3.41 s, 54 MB |
| `black-frames --threads 1`, the same | 5.96 s, 32 MB | 0.96 s, 29 MB | 3.41 s, 54 MB |
| `gpu-decode`, Main | 0.23 s, 9 MB | 0.10 s, 8 MB | 0.20 s, 21 MB |
| `black-frames`, Main | 0.23 s, 9 MB | 0.09 s, 9 MB | 0.17 s, 20 MB |

## What made the difference

- Vector kernels (SSE4.1 and NEON) for the bicubic and bilinear filters, the inverse transforms, and
  the loop filter's level and upright edges.
- Prediction is written straight into the frame and the residual added there, instead of through
  blocks copied in and out.
- The loop filter runs a macroblock row behind decoding, while the caches hold the samples.
- Coefficients of common codes are read with one table lookup from a window of the bit stream.
- Intra predictors are kept for two macroblock rows, not a picture, and frames are copied only
  where something still reads the original.

## Tried and dropped

- Testing `a0` of an upright edge's third pair in scalar code before loading its lines: no faster
  than testing the step across the edge alone, which is kept.
- A larger table of coefficients, or a smaller one (12 or 10 bits of lookup instead of 11): no faster.
