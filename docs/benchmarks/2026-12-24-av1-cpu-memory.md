# AV1 decoding on the processor, memory on several threads, 2026-12-24

`pieria-av1dec` at its default thread count before and after a change to what frames read ahead
hold, against ffmpeg's AV1 decoding (which is dav1d). "Before" is the decoder of
`2026-12-24-av1-cpu-blocks.md`, and the streams and machines are those of
`2026-12-24-av1-cpu-threads.md`. Two things differ from the notes before:

- The program reads a stream's units from the file one at a time, as ffmpeg does. It held the
  whole file until now, 25 MB at the high rate.
- Each stream but the one of a high rate was also timed four times over in one file. ffmpeg
  takes some 0.1 s to start, a quarter to a half of its time on the short streams.

What changed:

1. The tape holds a coefficient's level in 16 bits, not its dequantized value in 32. At most
   2.3 % of a stream's transform blocks have a level that doesn't fit, and keep the 32.
2. Film grain is added to 32 rows at a time, copied from the frame, not to a copy of it all.
3. Up to five threads read two frames ahead of the next to paint, not three.

## x86-64

Four cores, SSE4.2, no AVX, five threads; load average below 1 as each set of runs began. Median
wall time of five runs, and largest peak memory:

| | Before | After | ffmpeg |
|---|---|---|---|
| Flat | 0.289 s, 69 MB | 0.291 s, 65 MB | 0.325 s, 108 MB |
| Noisy | 0.384 s, 69 MB | 0.379 s, 66 MB | 0.349 s, 110 MB |
| Zoom | 0.443 s, 72 MB | 0.455 s, 71 MB | 0.405 s, 108 MB |
| Intra | 0.281 s, 48 MB | 0.285 s, 45 MB | 0.239 s, 85 MB |
| Zoom, 10 bits | 0.558 s, 120 MB | 0.550 s, 114 MB | 0.530 s, 158 MB |
| Grain, 10 bits | 0.404 s, 129 MB | 0.385 s, 125 MB | 0.363 s, 166 MB |
| High rate | 1.310 s, 135 MB | 1.311 s, 109 MB | 1.770 s, 118 MB |
| Together | 3.669 s | 3.656 s | 3.981 s |

Four times over, of three runs:

| | Before | After | ffmpeg |
|---|---|---|---|
| Flat | 1.093 s, 70 MB | 1.104 s, 68 MB | 0.972 s, 109 MB |
| Noisy | 1.446 s, 73 MB | 1.452 s, 71 MB | 1.053 s, 110 MB |
| Zoom | 1.726 s, 78 MB | 1.727 s, 71 MB | 1.248 s, 110 MB |
| Intra | 1.060 s, 52 MB | 1.065 s, 53 MB | 0.616 s, 86 MB |
| Zoom, 10 bits | 2.102 s, 126 MB | 2.113 s, 116 MB | 1.679 s, 161 MB |
| Grain, 10 bits | 1.488 s, 155 MB | 1.401 s, 145 MB | 1.010 s, 164 MB |
| Together | 8.915 s | 8.862 s | 6.578 s |

## aarch64

16 cores, 12 threads, provisional, as other work kept the load average between 5 and 9. Median
of nine runs, and of five for the longer files:

| | Before | After | ffmpeg |
|---|---|---|---|
| Flat | 0.06 s, 76 MB | 0.06 s, 78 MB | 0.11 s, 102 MB |
| Noisy | 0.08 s, 100 MB | 0.08 s, 100 MB | 0.12 s, 102 MB |
| Zoom | 0.10 s, 103 MB | 0.11 s, 98 MB | 0.12 s, 103 MB |
| Intra | 0.06 s, 84 MB | 0.06 s, 81 MB | 0.05 s, 85 MB |
| Zoom, 10 bits | 0.10 s, 162 MB | 0.10 s, 165 MB | 0.14 s, 171 MB |
| Grain, 10 bits | 0.09 s, 181 MB | 0.08 s, 169 MB | 0.10 s, 170 MB |
| High rate | 0.49 s, 156 MB | 0.49 s, 120 MB | 0.69 s, 121 MB |
| Together | 0.98 s | 0.98 s | 1.33 s |

Four times over:

| | Before | After | ffmpeg |
|---|---|---|---|
| Flat | 0.23 s, 78 MB | 0.23 s, 82 MB | 0.35 s, 108 MB |
| Noisy | 0.28 s, 117 MB | 0.30 s, 117 MB | 0.36 s, 108 MB |
| Zoom | 0.38 s, 121 MB | 0.41 s, 116 MB | 0.35 s, 105 MB |
| Intra | 0.19 s, 96 MB | 0.20 s, 88 MB | 0.11 s, 89 MB |
| Zoom, 10 bits | 0.39 s, 183 MB | 0.39 s, 172 MB | 0.46 s, 175 MB |
| Grain, 10 bits | 0.28 s, 199 MB | 0.27 s, 188 MB | 0.27 s, 171 MB |
| Together | 1.75 s | 1.80 s | 1.90 s |

With fewer threads, on the six longer files and the one of a high rate, before the third change,
which doesn't touch these counts:

| Threads | Together | Files that take more memory than ffmpeg |
|---|---|---|
| 12 | 2.21 s | 5 |
| 10 | 2.41 s | 2 |
| 9 | 2.56 s | 0 |
| 8 | 2.63 s | 0 |
| ffmpeg | 2.62 s | |

## What this says

- On x86-64 every stream now takes less memory than in ffmpeg, the high rate included, for the
  same time as before.
- The seven short streams together take 8 % less time than in ffmpeg there, but only for the one
  of a high rate: the other six take 6 % more, and 35 % more when they are four times as long.
  That is the fairer measure of a film, as ffmpeg's start-up no longer hides that Pieria uses
  twice its processor time.
- On aarch64 three of the longer files still take 8 to 11 % more memory than in ffmpeg. A third of
  the process there is room the system's allocator keeps between buffers.
