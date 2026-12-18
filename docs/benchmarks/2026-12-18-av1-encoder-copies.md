# AV1 encoder: copies and filter work cut, 2026-12-18

Four changes to `pieria-av1enc` that leave every stream as it was, measured at preset 5 as
`2026-12-18-av1-fast-preset.md` was (60 frames at 1920 × 1080, the deblocking filter alone,
targets of 5 and 10 Mbit/s on clips A, B and C):

- a superblock row's search copies from the row above only the columns finished since its
  last copy, where it copied the whole edge before each superblock, under that row's lock;
- the picture is copied in by rows, where it was copied sample by sample;
- inter prediction skips the eight products of a pass whose vector component is a whole
  sample, where the filter is the identity;
- the deblocking filter steps over the places inside a transform block that hold no edge.

## Results

Wall time, with processor time in brackets, before and after; the streams are the same byte
for byte.

aarch64, 16 cores (12 fast, 4 efficient), under other load:

| Clip, target | 16 threads before | after | 1 thread before | after |
|---|---|---|---|---|
| A, 5 Mbit/s | 1.92 s (5.69) | 1.63 s (4.30) | 4.95 s (4.90) | 3.65 s (3.64) |
| A, 10 Mbit/s | 2.86 s (9.43) | 2.47 s (8.00) | 7.85 s (7.78) | 6.47 s (6.45) |
| B, 5 Mbit/s | 1.77 s (3.33) | 1.45 s (2.84) | 2.92 s (2.84) | 2.41 s (2.39) |
| B, 10 Mbit/s | 2.09 s (4.59) | 1.79 s (3.95) | 4.03 s (3.87) | 3.32 s (3.30) |
| C, 5 Mbit/s | 2.05 s (4.26) | 1.68 s (3.57) | 3.51 s (3.47) | 3.09 s (2.99) |
| C, 10 Mbit/s | 2.21 s (4.72) | 1.90 s (4.08) | 4.04 s (4.02) | 3.49 s (3.47) |

x86-64, 4 cores without AVX, 4 threads, idle:

| Clip, target | Before | After | SVT-AV1 preset 10 |
|---|---|---|---|
| A, 5 Mbit/s | 11.31 s (26.69) | 9.43 s (20.92) | 2.62 s (7.64) |
| A, 10 Mbit/s | 19.49 s (47.46) | 16.73 s (40.34) | 3.12 s (8.97) |
| B, 5 Mbit/s | 8.42 s (14.99) | 7.52 s (13.05) | 2.21 s (5.59) |
| B, 10 Mbit/s | 10.75 s (20.77) | 9.73 s (18.55) | 2.17 s (5.80) |
| C, 5 Mbit/s | 10.35 s (18.59) | 9.15 s (16.18) | 2.96 s (8.68) |
| C, 10 Mbit/s | 12.25 s (21.75) | 10.74 s (19.06) | 3.16 s (9.07) |

Wall time falls 14 to 18 % on 16 threads and 12 to 26 % on one on aarch64, and 9 to 17 % on
x86-64. Against SVT-AV1 preset 10 on the same machine, preset 5 now takes 4.2 to 6.4 times its
wall time on aarch64 (0.25 to 0.45 s for SVT-AV1 at these six points) and 3.1 to 5.4 times
on x86-64. The speed rule is not met.

On one thread, an inter frame of clip B at a fixed quantizer went from 43 ms to 36 ms:
copying the picture in from 2.0 to 1.2 ms, the search from 30 to 24.5 ms, the deblocking
filter from 6.6 to 5.5 ms; writing stays at 4.2 ms.

## What limits it now

- Threads: on 16 threads the search of that frame still takes 9.3 ms, against 24.5 ms on
  one. Spinning before waiting on the row above changed nothing, so the wait is not what
  holds it back: rows that hold most of the work can't run ahead of the row above them. Four
  tiles (two columns, two rows) bring it to 7.2 ms, and the writing from 4.2 to 1.7 ms. The
  deblocking filter and the writing of a tile run on one thread.
- Processor time is spread: inter prediction 17 %, the deblocking filter 15 %, sums of
  absolute differences 11 %, the forward transform 8 %, its inverse 6 %, writing 9 %,
  copying and clearing 9 %. No one routine would halve it.
