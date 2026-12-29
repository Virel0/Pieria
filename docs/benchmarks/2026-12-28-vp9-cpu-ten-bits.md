# VP9 on the processor against ffmpeg, fourth pass and 10 and 12 bits, 2026-12-28

On the small x86-64 machine the decode of an 8-bit film went from 1.18 times ffmpeg's wall time to
1.03, and its credits search from 0.96 to 0.76. Where the file names its colour matrix that search
went from 1.36 to 1.03. Streams of 10 and 12 bits were measured for the first time: the decode at 10
bits took 2.64 times ffmpeg's and takes 1.11 now, and at 12 bits it went from 3.2 to 1.4. So the
decode on x86-64 is still slower than ffmpeg's at every depth, by 3 % at 8 bits.

## Method

The machines, ffmpeg and the 8-bit film are those of the page before
(`2026-12-28-vp9-cpu-faster.md`): 720 frames at 1920x818, on aarch64 with 16 cores and on x86-64 with
4 cores and SSE4.2 at most. Three more files are made from the film's frames: one whose container
names `bt709`, one of 20 s whose probabilities adapt after each frame, and one encoded at 10 bits;
and an IVF of 360 frames at 12 bits. The jobs are `bench/compare.py`'s with `--api cpu`, Pieria's and
ffmpeg's in turns: on x86-64, idle, medians of five runs after and three before (three for the
transcode); on aarch64, sets of seven or nine runs, two sets before and three after.

The aarch64 machine was under heavy other load all through (a load average of 30 to 340 on 16
cores). Its ratios are given for every set, and they swing widely; for the steps it has instructions
on one thread, which the load doesn't change.

## The jobs on x86-64

Wall time, then processor time in brackets, then peak memory.

| File | Job | Before | After | ffmpeg | Ratio before | Ratio after |
|---|---|---|---|---|---:|---:|
| 8 bits | credits search | 2.31 s (8.5), 59 MiB | 1.78 s (6.4), 53 MiB | 2.35 s (7.0), 85 MiB | 0.96 | 0.76 |
| 8 bits | decode | 3.18 s (11.9), 64 MiB | 2.74 s (10.4), 61 MiB | 2.65 s (8.4), 123 MiB | 1.18 | 1.03 |
| 8 bits | transcode | 11.29 s (44.2), 147 MiB | 10.81 s (42.5), 141 MiB | 11.38 s (43.4), 300 MiB | 0.98 | 0.95 |
| 8 bits, matrix named | credits search | 3.20 s (12.0), 79 MiB | 2.42 s (9.1), 72 MiB | 2.36 s (7.0), 85 MiB | 1.36 | 1.03 |
| 8 bits, matrix named | decode | 3.14 s (11.9), 66 MiB | 2.74 s (10.4), 61 MiB | 2.66 s (8.4), 121 MiB | 1.16 | 1.03 |
| 8 bits, adapting | credits search | 1.87 s (6.3), 46 MiB | 1.57 s (5.3), 44 MiB | 2.07 s (4.9), 111 MiB | 0.90 | 0.76 |
| 8 bits, adapting | decode | 2.61 s (9.1), 58 MiB | 2.29 s (8.0), 51 MiB | 2.22 s (5.8), 126 MiB | 1.17 | 1.03 |
| 10 bits | credits search | 6.01 s (21.9), 94 MiB | 2.79 s (10.5), 80 MiB | 3.70 s (11.5), 112 MiB | 1.62 | 0.76 |
| 10 bits | decode | 11.60 s (40.8), 113 MiB | 4.82 s (18.6), 95 MiB | 4.34 s (14.8), 177 MiB | 2.64 | 1.11 |

At 12 bits the decoder alone, with no picture written, takes 2.93 s (11.0) in 83 MiB, from 6.73 s
(24.1) in 97 MiB; ffmpeg takes 2.06 s (6.4) in 100 MiB.

Every decoded sample is ffmpeg's. The black seconds are those found before; with the matrix named
Pieria finds 9 and ffmpeg 8, as on the page before.

## The jobs on aarch64

The ratio of wall time to ffmpeg's in each set, in the order run, and peak memory over the sets.

| File | Job | Ratios before | Ratios after | Memory after | ffmpeg's memory |
|---|---|---|---|---:|---:|
| 8 bits | credits search | 0.96, 0.87 | 0.69, 0.71, 0.72 | 89 to 107 MiB | 85 to 87 MiB |
| 8 bits | decode | 1.08, 1.04 | 0.82, 1.07, 0.94 | 69 to 87 MiB | 104 to 113 MiB |
| 8 bits | transcode | 1.04, 1.04 | 1.01, 1.19, 0.68 | 179 to 197 MiB | 452 MiB |
| 8 bits, matrix named | credits search | 1.58, 1.09 | 1.40, 1.20, 0.79 | 91 to 111 MiB | 85 to 88 MiB |
| 8 bits, matrix named | decode | 1.19, 1.04 | 1.52, 2.07, 0.77 | 74 to 88 MiB | 102 to 107 MiB |
| 8 bits, adapting | credits search | 0.75, 0.63 | 0.64, 0.56, 0.49 | 55 to 91 MiB | 171 to 174 MiB |
| 8 bits, adapting | decode | 1.03, 0.69 | 0.81, 0.71, 0.62 | 67 to 80 MiB | 179 to 191 MiB |
| 10 bits | credits search | 1.42, 1.30 | 0.74, 0.71, 0.65 | 100 to 119 MiB | 138 to 139 MiB |
| 10 bits | decode | 2.45, 2.40 | 1.49, 1.26, 0.83 | 110 to 131 MiB | 176 to 201 MiB |

The first of the three sets after had no bound yet on the spare rows of blocks (below). The file with
its matrix named holds the same video as the one without, so the ratios of its decode, 0.77 to 2.07,
show how far the load moves them: whether the decode and the transcode at 8 bits meet ffmpeg's time
here isn't settled.

On one thread the 8-bit film takes 5.16 s of processor time, from 6.46 s, and ffmpeg 3.83 s; the
10-bit one 8.35 s from 19.76 s, and ffmpeg 6.67 s; and the 12-bit one 5.28 s from 13.38 s, and ffmpeg
3.57 s.

## Each step of the decoder

One thread, then the default threads, on x86-64; thousand millions of instructions on one thread
on aarch64. The film at 8 bits and the one at 10, the decoder alone. A dash is a step not measured
apart.

| Step | x86-64, 8 bits | x86-64, 10 bits | aarch64, 8 bits | aarch64, 10 bits |
|---|---|---|---:|---:|
| Before | 10.02 s, 3.08 s | 37.15 s, 11.51 s | 50.8 | 226.6 |
| Interpolation above 8 bits in vector code | – | – | – | 122.3 |
| Transforms above 8 bits in 16-bit lanes where they fit | 9.96 s, 3.03 s | 19.05 s, 5.72 s | – | 88.6 |
| Only the coefficients that aren't 0 kept | 9.65 s, 2.95 s | 17.76 s, 5.37 s | 48.5 | 81.8 |
| Only the motion vector candidates a block takes | 9.24 s, 2.84 s | 16.68 s, 5.09 s | 46.6 | 76.9 |
| Rows of blocks used again across frames | 9.20 s, 2.78 s | 16.70 s, 4.98 s | 46.5 | – |
| Motion vectors of 4x4 blocks kept apart | 9.17 s, 2.73 s | – | 46.3 | 76.3 |
| Loop filter above 8 bits where the samples lie | 9.15 s, 2.71 s | 15.85 s, 4.81 s | 46.3 | 68.7 |

ffmpeg takes 6.16 s and 2.34 s at 8 bits on x86-64, 9.66 s and 3.64 s at 10 bits, and 26.4 and 39.1
thousand million instructions on aarch64.

- **Transforms above 8 bits** ran in 64 bits. No number of a transform is above the sum of the
  block's coefficients, signs dropped, plus the rounding, so that sum says beforehand whether 16-bit
  lanes hold all of it (`transform/reach.rs`, whose test works the bound out for every kind and size).
- **The credits search** leaves out the frames between the last one it looks at and the next key
  frame (`docs/decisions/black-frames.md`). On aarch64 that took the search with the matrix named from
  0.69 to 0.60 s, and the one at 10 bits from 1.22 to 1.10 s, before the steps above.
- **Spare rows of blocks** are kept up to 16. With no bound the film peaked at 71 to 81 MiB at eight
  threads on aarch64, with 16 at 68 to 71, and with 6 at 66 to 69; on x86-64 6 cost 0.7 %.

## Tried and left out

- **NV12 written a row of superblocks at a time** as rows become final, while they are in the
  processor's caches: 2.70 s against 2.70 s on x86-64.
- **The interpolation's sums rounded by a multiplication,** which saves two instructions a register:
  2.69 s against 2.70 s on x86-64.
- **One check for several boolean reads** of a coefficient: 9.21 s against 9.24 s on one thread on
  x86-64, 1.3 % fewer instructions on aarch64.
- **Reference and destination rows of chroma fetched ahead:** 9.21 s against 9.15 s on one thread
  on x86-64.
- **Frames nothing is predicted from,** left out of the credits search wherever they lie, going by the
  headers: no frame of the film or of the 10-bit stream is kept in no slot, and of the film's 773
  only 10 are named as a reference by no later frame (8 of 803 at 10 bits), most of which the search leaves
  out already as the end of a group. So there is nothing to gain, and the code went.
- **More workers on x86-64:** 5, 6, 7, 8 and 10 took 2.71, 2.69, 2.69, 2.68 and 2.68 s, in 54 to
  82 MiB.

## What is left

- **The decode on x86-64.** At the default threads the four cores are busy for 95 % of the time and the
  decoder takes 10.4 s of processor time to ffmpeg's 8.4 s. A profile of the decode there has 20 % in
  reading coefficients, 15 % in the interpolation kernels, 14 % in the loop filter, 8 % in reading the blocks'
  modes and 7 % in the transforms.
- **The aarch64 rows,** on a machine at rest.
- **10 and 12 bits.** A profile of one thread at 10 bits has 22 % in the loop filter and 19 % in the
  interpolation kernels.
- **Memory of the credits search on aarch64** at the default eight workers, 89 to 107 MiB against
  ffmpeg's 85 to 88. Seven workers took 78 to 83 MiB, and were not timed against ffmpeg.
