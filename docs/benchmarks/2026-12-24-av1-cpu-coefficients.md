# AV1 decoding on the processor, reading coefficients, 2026-12-24

`pieria-av1dec` before and after a change to how a transform block's coefficients are read,
against ffmpeg's AV1 decoding (which is dav1d). The streams, machines, programs and ways of
running them are those of `2026-12-24-av1-cpu-threads.md`, whose decoder is "before".

What changed:

1. A symbol of four is read, and its CDF adapted, in SSE4.1 or NEON.
2. The scans hold what follows from a coefficient's place, so nothing of it is worked out for
   each coefficient.
3. The loops over levels and over signs hold the symbol decoder's state themselves, and
   whether a level is zero no longer takes a branch.

## Results

x86-64 (four cores, SSE4.2, no AVX), load average below 1 as each set of runs began, median
wall time and largest peak memory:

| | One thread, before | after | Default threads, before | after | ffmpeg |
|---|---|---|---|---|---|
| Flat | 1.395 s | 1.276 s | 0.455 s, 94 MB | 0.429 s, 98 MB | 0.325 s, 109 MB |
| Noisy | 1.832 s | 1.715 s | 0.610 s, 98 MB | 0.584 s, 97 MB | 0.350 s, 110 MB |
| Zoom | 1.854 s | 1.767 s | 0.659 s, 99 MB | 0.628 s, 101 MB | 0.405 s, 110 MB |
| Intra | 1.592 s | 1.557 s | 0.461 s, 78 MB | 0.452 s, 76 MB | 0.240 s, 85 MB |
| Zoom, 10 bits | 2.277 s | 2.137 s | 0.776 s, 145 MB | 0.739 s, 146 MB | 0.523 s, 158 MB |
| Grain, 10 bits | 1.658 s | 1.585 s | 0.557 s, 160 MB | 0.534 s, 170 MB | 0.366 s, 164 MB |
| High rate | 5.946 s | 4.573 s | 2.054 s, 180 MB | 1.503 s, 185 MB | 1.773 s, 115 MB |
| Together | 16.555 s | 14.609 s | 5.571 s | 4.870 s | 3.982 s |

Memory on one thread is the same, and at the default count moves with how the threads happen
to meet: nothing in what a frame keeps changed.

aarch64, provisional, as other work kept the load average between 17 and 80. Processor time on
one thread, and wall time at the default count beside ffmpeg's, taking turns:

| | One thread, before | after | Default threads, before | after | ffmpeg |
|---|---|---|---|---|---|
| Flat | 0.396 s | 0.391 s | 0.142 s | 0.132 s | 0.177 s |
| Noisy | 0.515 s | 0.510 s | 0.178 s | 0.156 s | 0.188 s |
| Zoom | 0.553 s | 0.556 s | 0.184 s | 0.176 s | 0.223 s |
| Intra | 0.430 s | 0.424 s | 0.113 s | 0.097 s | 0.080 s |
| Zoom, 10 bits | 0.771 s | 0.735 s | 0.205 s | 0.187 s | 0.235 s |
| Grain, 10 bits | 0.554 s | 0.546 s | 0.168 s | 0.158 s | 0.156 s |
| High rate | 2.425 s | 1.997 s | 0.757 s | 0.626 s | 0.797 s |

## What this says

On x86-64 the high rate takes 23 % less time on one thread, and 27 % less at the default count,
which is 15 % less than ffmpeg. The other streams, where fewer coefficients are read, take 2 to 9 %
less, and are still behind ffmpeg there. On aarch64 only the high rate gains much.

What is left of a level's time is waiting: each symbol needs the range the one before it left.
