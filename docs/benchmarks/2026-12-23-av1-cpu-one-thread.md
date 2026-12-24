# AV1 decoding on the processor, one thread, 2026-12-23

`pieria-av1dec` before and after each of the steps that make it faster without vector code or
threads (`docs/decisions/av1-cpu-decoder.md`), against dav1d and ffmpeg's AV1 decoding (which
is dav1d) on one thread:

1. **Reading:** symbols and coefficients read faster, and the inverse transforms on several
   rows or columns at once.
2. **Filters:** the filters after the tiles in place, in steps of 64 rows, with no copy of the
   frame, each on several samples at once.
3. **Prediction:** inter prediction in 16-bit numbers, a row at a time, with the filters a
   whole-sample motion vector doesn't need left out; and the frames handed on written a row
   at a time.
4. **Bytes:** the pictures of streams of 8 bits held in bytes in place of 16-bit numbers.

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
first stage and from each step. dav1d ran as `dav1d --threads 1 --muxer yuv -o /dev/null` and
ffmpeg as `ffmpeg -threads 1 -c:v libdav1d -i IN -f null -`, both with their vector code. They
took turns. The tables give the median wall time and the largest peak memory; processor time
was within 1 % of wall time for Pieria.

- **x86-64:** a low-power processor of four cores with SSE4.2 and no AVX, glibc builds, load
  average at most 1, three runs each.
- **aarch64:** desktop-class, five runs each. These times are provisional: other work kept the
  load average between 5 and 8.

## Results

x86-64, seconds and peak MB:

| | First stage | Reading | Filters | Prediction | Bytes | dav1d | ffmpeg |
|---|---|---|---|---|---|---|---|
| Flat | 7.22, 89 MB | 5.73, 89 MB | 4.08, 78 MB | 1.98, 76 MB | 1.87, 47 MB | 0.46, 34 MB | 0.52, 88 MB |
| Noisy | 11.12, 88 MB | 9.71, 89 MB | 5.52, 78 MB | 3.23, 76 MB | 3.08, 47 MB | 0.57, 34 MB | 0.63, 88 MB |
| Zoom | 9.98, 88 MB | 9.01, 88 MB | 5.91, 77 MB | 3.17, 76 MB | 3.07, 47 MB | 0.62, 34 MB | 0.68, 88 MB |
| Intra | 11.76, 37 MB | 9.39, 38 MB | 2.57, 32 MB | 2.44, 32 MB | 2.39, 23 MB | 0.46, 15 MB | 0.55, 65 MB |
| Zoom, 10 bits | 11.73, 92 MB | 10.39, 92 MB | 6.95, 82 MB | 4.07, 79 MB | 4.06, 80 MB | 0.84, 63 MB | 0.88, 116 MB |
| Grain, 10 bits | 8.33, 85 MB | 7.39, 85 MB | 4.44, 81 MB | 3.17, 79 MB | 3.22, 79 MB | 0.55, 69 MB | 0.63, 126 MB |
| High rate | 15.79, 103 MB | 9.20, 104 MB | 6.70, 98 MB | 6.40, 98 MB | 6.23, 68 MB | 2.13, 37 MB | 2.27, 96 MB |

aarch64, seconds and peak MB:

| | First stage | Reading | Filters | Prediction | Bytes | dav1d |
|---|---|---|---|---|---|---|
| Flat | 1.79, 110 MB | 1.39, 113 MB | 1.08, 89 MB | 0.54, 78 MB | 0.53, 66 MB | 0.20, 33 MB |
| Noisy | 2.73, 112 MB | 2.34, 115 MB | 1.52, 85 MB | 0.86, 102 MB | 0.86, 74 MB | 0.21, 33 MB |
| Zoom | 2.40, 114 MB | 2.12, 115 MB | 1.71, 78 MB | 0.94, 86 MB | 0.92, 78 MB | 0.23, 33 MB |
| Intra | 2.68, 57 MB | 2.10, 56 MB | 1.13, 34 MB | 1.10, 41 MB | 1.10, 41 MB | 0.17, 10 MB |
| Zoom, 10 bits | 2.85, 121 MB | 2.43, 109 MB | 1.86, 92 MB | 1.06, 99 MB | 1.05, 105 MB | 0.33, 60 MB |
| Grain, 10 bits | 2.12, 110 MB | 1.86, 108 MB | 1.27, 85 MB | 0.91, 95 MB | 0.92, 98 MB | 0.20, 66 MB |
| High rate | 4.90, 118 MB | 2.51, 114 MB | 1.98, 100 MB | 1.97, 112 MB | 1.94, 84 MB | 1.18, 39 MB |

## What this says

On x86-64 the first step takes 10 to 21 % off the streams at an ordinary rate and 42 % off the
one at a high rate, where coefficients are most of the work. The second takes a further 27 to
43 % off, and 73 % off the stream of intra frames, where little else was left. The third takes
29 to 52 % off the streams that are mostly inter frames, and 4 to 5 % off the other two. The
fourth is for memory: it takes 9 to 30 MB off the streams of 8 bits, which then peak at about
half of ffmpeg's memory (68 MB against 96 at the high rate) and still above dav1d's, and 2 to
5 % off their time. The decoder still takes 3 to 6 times dav1d's time there, and the speed
rule (`docs/decisions/speed-and-memory.md`) isn't met.

What is left is spread out. In a profile of the noisy stream on aarch64 CDEF takes 32 % of the
time, the other filters after the tiles about 20 %, reading and adding coefficients 20 % and
the interpolation filters 16 %.
