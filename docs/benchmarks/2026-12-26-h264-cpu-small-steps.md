# H.264 films by small steps, 2026-12-26

`2026-12-26-h264-cpu-films.md` found `pieria-h264` at twice ffmpeg's processor time on films,
with no part of the decoder to blame. Here twenty-six small changes were made, measured one at a
time and kept together. They take 27 and 24 % off its instructions on two films and 20 and 17 %
off its cycles on one thread. It is still behind: 1.5 times ffmpeg's cycles, where it was 1.8 to
1.9.

## Method

- **Streams.** The 1080p film of the earlier note (High, 1,440 pictures, 4 Mbit/s) and the first
  120 s of Sintel (Blender Foundation, CC BY 3.0; High, 2048x872, 2,880 pictures, 2.2 Mbit/s).
  Steps were timed on 300 pictures of each. To look for losses: 200 pictures of Sintel coded
  again by libx264 at 10 bits (preset medium, `-crf 20`), 3,000 pictures of a 640x360 Constrained
  Baseline film, and 60 pictures at 1080p at 5 Mbit each, about 128 Mbit/s.
- **Machine.** x86-64, 4 cores without hardware threads, SSE4.2 at most; ffmpeg n9.1. Pieria was
  built for glibc in the `rust:1.99-slim-trixie` container.
- **Figures** are the kernel's counters over whole runs. Instructions repeat to five digits, so
  they decided each step: kept where they fell on the mean of both films and neither film got
  slower. Cycles move by 2 to 5 % with where functions fall in memory, so the totals below are
  the mean of builds with functions aligned to 16, 32, 64 and 128 bytes (32 and 64 for whole
  films and for threads).
- ffmpeg ran as `ffmpeg -i IN -f null -`, which writes no picture; Pieria decoded and dropped its
  pictures.
- Before is the commit this work began from, which has the earlier note's entropy coding and
  first six steps in it.

## Before and after

Whole films, billions of cycles, instructions in brackets:

| | before | after | ffmpeg | after, to ffmpeg |
|---|---|---|---|---|
| 1080p film, one thread | 57.8 (117.2) | 46.5 (85.2) | 30.5 (52.3) | 1.52 |
| Sintel, one thread | 88.3 (178.0) | 73.5 (135.0) | 49.5 (88.6) | 1.49 |
| 1080p film, default threads | 67.1 (119.9) | 55.8 (87.7) | 34.7 (54.8) | 1.61 |
| Sintel, default threads | 108.9 (182.6) | 93.1 (139.4) | 61.5 (92.2) | 1.51 |

The clips, one thread:

| | before | after | ffmpeg | after, to ffmpeg |
|---|---|---|---|---|
| 1080p film | 10.67 (21.57) | 8.39 (15.04) | 5.67 (9.58) | 1.48 |
| Sintel | 10.00 (19.90) | 8.31 (15.09) | 5.71 (9.98) | 1.46 |
| Sintel, 10 bits | 9.49 (17.44) | 8.13 (14.20) | 5.69 (8.17) | 1.43 |
| 640x360 film | 10.05 (23.80) | 8.12 (18.56) | 5.73 (11.61) | 1.42 |
| 1080p, 128 Mbit/s | 14.74 (28.52) | 14.37 (27.40) | 11.65 (18.64) | 1.23 |

The default threads, five for Pieria:

| | before | after | ffmpeg | after, to ffmpeg |
|---|---|---|---|---|
| 1080p film | 12.40 (22.14) | 10.15 (15.56) | 6.55 (10.10) | 1.55 |
| Sintel | 12.09 (20.38) | 10.36 (15.56) | 6.92 (10.33) | 1.50 |
| 640x360 film | 12.27 (24.51) | 10.35 (19.30) | 6.47 (12.12) | 1.60 |
| 1080p, 128 Mbit/s | 14.98 (28.61) | 14.63 (27.50) | 11.74 (18.66) | 1.25 |

No stream timed got slower.

Whole jobs, `transcode` to six-second segments of H.264 at the default threads beside ffmpeg with
libx264 (`-preset veryfast`), at the same bit rate asked for: medians of three runs (Sintel:
means of two), processor time in brackets.

| | before | after | ffmpeg |
|---|---|---|---|
| 1080p film to 720 rows, 3 Mbit/s | 21.46 s (84.4) | 20.57 s (80.8) | 19.17 s (74.4) |
| 1080p film, 6 Mbit/s | 32.14 s (127.4) | 31.10 s (123.2) | 31.85 s (123.6) |
| Sintel to 720 rows, 3 Mbit/s | 47.76 s (188.3) | 46.26 s (182.4) | 48.78 s (189.1) |

The 1080p film to 720 rows was 12 % behind ffmpeg and is 7 % behind; the other two are 2 and 5 %
ahead. The bits spent differ, so the two didn't do quite the same work: Pieria's segments hold
2.7, 5.0 and 2.9 Mbit/s and ffmpeg's 3.0, 5.9 and 3.0. Peak memory is what it was, under half of
ffmpeg's.

The same with as many bits as ffmpeg spends: Pieria is asked for 4 to 24 % more, so that both write
the same rate. This build also hands pictures from the decoder to the encoder without a copy. Means
of three runs for the first three jobs and of two for the others:

| | Pieria | ffmpeg | Pieria's time | kbit/s, Pieria and ffmpeg | peak MiB |
|---|---|---|---|---|---|
| 1080p film to 720 rows | 20.01 s | 19.21 s | +4 % | 3082, 2995 | 132, 303 |
| 1080p film | 32.12 s | 31.91 s | +1 % | 6119, 5932 | 207, 467 |
| Sintel to 720 rows | 44.76 s | 48.83 s | -8 % | 2992, 2972 | 138, 386 |
| Sintel | 58.24 s | 58.73 s | -1 % | 5883, 5909 | 181, 458 |
| H.265 1080p film, 10 bits, to 720 rows | 21.54 s | 24.54 s | -12 % | 3081, 3007 | 127, 325 |
| H.265 1080p film, 10 bits | 36.14 s | 42.72 s | -15 % | 6110, 5961 | 194, 489 |
| H.265 1080p film, 8 bits, to 720 rows | 20.38 s | 23.74 s | -14 % | 3090, 2992 | 102, 294 |

So the 1080p H.264 film still misses the speed rule, by 4 % scaled to 720 rows and 1 % at its size.

## What helped

Percentages are of x86-64's instructions on the two films, each step's against the one before.

- **Motion** (about 8 %). How a macroblock's motion is split is noted when it is read, so neither
  prediction nor the deblocking filter searches the grids for blocks that move as one (3 %);
  vectors, references and counts are written in whole rows; direct prediction finds both lists'
  neighbours together (2.6 and 1.1 %).
- **Kernels compiled for each block size** (7 to 8 %). A block's rows are checked once and read
  through a window, in loops whose length the compiler knows (2.4 and 3.3 % for luma, 1.5 and
  1.9 % for an 8x8 chroma block); a quarter sample is averaged in the registers its half samples
  are in (0.8 %); a block inside a picture held whole passes by the code that copies a window
  (1.7 %).
- **Deblocking** (3 to 4 %). Thresholds come by reference from a table for every QP (1.9 and
  2.4 %); the macroblocks beside are not copied; a macroblock whose QPs filter nothing is passed
  over, which gave 7.9 % on one stream with low QPs and cost another 0.7 % until later steps.
- **Intra prediction** (about 3 %). Directional modes copy whole rows off a line of filtered
  neighbours (1.4 and 2.3 %), and read only the sides they predict from.
- **What isn't there** (about 3 %). A macroblock with no coefficients clears, transforms and
  lists none; one whose counts and modes already are what they would become leaves them (0.9 and
  0.7 %).
- **Lookups done once** (about 2 %). The place of the macroblock, CABAC's contexts, a block's
  references and a row's progress.

The tool that found most of them was a histogram of instructions by compiled function and source
line, sampled by stepping the program one instruction at a time. A profile by time shows where
the processor waits, and here the cost is mostly the number of instructions.

## Tried and dropped

Each was exact. Instructions on the two films, x86-64 unless said:

- chroma filters compiled for every block size: +0.9 and +1.1 %, where doing so for 8x8 and 4x4
  alone was kept;
- a block's setup compiled apart for MBAFF's field macroblocks: +0.7 and +0.6 %;
- the outer edges' QPs worked out ahead in place of copying the macroblocks: +0.8 and +1.4 %;
- the deblocking loop by row and column, with no division: +0.4 to +1.2 %;
- strengths of 0 not spread over an edge's lanes: +0.7 and +1.0 % on aarch64;
- CABAC's engine held in a local through a vector difference's bins: +0.06 %, and 2 % more
  cycles;
- a skipped macroblock's neighbours looked up by reference for its flag: +0.06 and +0.05 %;
- vector differences of 0 left unwritten: -0.06 %, with more branches mispredicted and no cycles
  gained;
- a row filter that loads its samples again for each tap, SSSE3 in the filters, strengths told
  whether an edge is inside, bi-predicted blocks written straight from the references, and the
  way for macroblocks copied whole tried on split ones too: no gain.

## What is left

Shares of instructions on both films before the last two steps: the deblocking loop with the
filters compiled into it 16 %, prediction outside its filters about 17 % and the filters 14 %,
the macroblock layer 7 %, CABAC's residuals 6 %. Within each the cost is spread over dozens of
lines. Of the last four steps tried, one gave 1.7 %, one under 0.1 % and two nothing.

At the default threads Pieria spends 20 and 27 % more cycles than on one thread, and ffmpeg 14
and 24 %. That is the next thing to look at.
