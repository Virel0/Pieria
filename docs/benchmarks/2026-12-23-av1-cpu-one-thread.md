# AV1 decoding on the processor, one thread, 2026-12-23

`pieria-av1dec` before and after the first of the steps that make it faster without vector
code or threads (`docs/decisions/av1-cpu-decoder.md`), against dav1d and ffmpeg's AV1 decoding
(which is dav1d) on one thread. This step is the reading of symbols and coefficients and the
inverse transforms; prediction and the filters are as they were.

## Method

Seven streams made by SVT-AV1 through ffmpeg at 1920 × 1080, 8 bits and 60 frames where
nothing else is said, preset 8:

- **Flat:** `testsrc2`, `crf=32`, 1.9 MB.
- **Noisy:** the same with `noise=alls=8:allf=t`, `crf=35`, 1.6 MB.
- **Zoom:** `mandelbrot`, `crf=45`, 1.5 MB.
- **Intra:** `mandelbrot` with the noise, every frame intra, `crf=32`, 20 frames, 1.0 MB.
- **Zoom, 10 bits:** `mandelbrot` with the noise, `crf=40`, 2.3 MB.
- **Grain, 10 bits:** the 1080p stream of `2026-12-23-av1-cpu-first.md`, 30 frames, 1.1 MB.
- **High rate:** the noisy one with more noise (`alls=20`), preset 6, `crf=22`, 30 frames,
  25 MB.

Pieria ran as a small program that pushes each temporal unit to `pieria_av1dec::Decoder` and
drops the frames it hands on (a release build with link-time optimization), built from the
stage before and from this one. dav1d ran as `dav1d --threads 1 --muxer yuv -o /dev/null` and
ffmpeg as `ffmpeg -threads 1 -c:v libdav1d -i IN -f null -`, both with their vector code. They
took turns. The tables give the median wall time and the largest peak memory; processor time
was within 1 % of wall time for Pieria.

- **x86-64:** a low-power processor of four cores with SSE4.2 and no AVX, glibc builds, load
  average at most 1, three runs each.
- **aarch64:** desktop-class, five runs each. These times are provisional: other work kept the
  load average between 5 and 8.

## Results

x86-64, seconds and peak MB:

| | Before | This step | dav1d | ffmpeg |
|---|---|---|---|---|
| Flat | 7.22, 89 MB | 5.73, 89 MB | 0.46, 34 MB | 0.52, 88 MB |
| Noisy | 11.12, 88 MB | 9.71, 89 MB | 0.57, 34 MB | 0.63, 88 MB |
| Zoom | 9.98, 88 MB | 9.01, 88 MB | 0.62, 34 MB | 0.68, 88 MB |
| Intra | 11.76, 37 MB | 9.39, 38 MB | 0.46, 15 MB | 0.55, 65 MB |
| Zoom, 10 bits | 11.73, 92 MB | 10.39, 92 MB | 0.84, 63 MB | 0.88, 116 MB |
| Grain, 10 bits | 8.33, 85 MB | 7.39, 85 MB | 0.55, 69 MB | 0.63, 126 MB |
| High rate | 15.79, 103 MB | 9.20, 104 MB | 2.13, 37 MB | 2.27, 96 MB |

aarch64, seconds and peak MB:

| | Before | This step | dav1d |
|---|---|---|---|
| Flat | 1.79, 110 MB | 1.39, 113 MB | 0.20, 33 MB |
| Noisy | 2.73, 112 MB | 2.34, 115 MB | 0.21, 33 MB |
| Zoom | 2.40, 114 MB | 2.12, 115 MB | 0.23, 33 MB |
| Intra | 2.68, 57 MB | 2.10, 56 MB | 0.17, 10 MB |
| Zoom, 10 bits | 2.85, 121 MB | 2.43, 109 MB | 0.33, 60 MB |
| Grain, 10 bits | 2.12, 110 MB | 1.86, 108 MB | 0.20, 66 MB |
| High rate | 4.90, 118 MB | 2.51, 114 MB | 1.18, 39 MB |

## What this says

On x86-64 the step takes 10 to 21 % off the streams at an ordinary rate and 42 % off the one
at a high rate, where coefficients are most of the work. The decoder still takes 4 to 21 times
dav1d's time there, and the speed rule (`docs/decisions/speed-and-memory.md`) isn't met.

What is left is mostly the filters and prediction. In a profile of the noisy stream on aarch64
CDEF takes about 34 % of the time, inter prediction 23 % and the copies and loops around the
filters 12 %; reading and the transforms are now small.
