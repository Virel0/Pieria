# AV1 decoding on the processor, inverse transforms, 2026-12-24

`pieria-av1dec` before and after the inverse transforms went to SSE4.1, against ffmpeg's AV1
decoding (which is dav1d). The streams, machine, programs and ways of running them are those of
`2026-12-24-av1-cpu-threads.md`, and "before" is the decoder of
`2026-12-24-av1-cpu-coefficients.md`.

What changed:

1. The steps of the transforms are written once over lanes, and compiled for lanes of SSE4.1:
   eight of 16 bits where a block's coefficients are small enough for them, four of 32 bits
   otherwise.
2. A block is transformed and added to its prediction as a whole within one function compiled
   for the instructions, so the processor is asked once a block.


## Results

x86-64 (four cores, SSE4.2, no AVX), load average below 1 as each set of runs began, median
wall time of five runs (three on one thread) and largest peak memory:

| | One thread, before | after | Default threads, before | after | ffmpeg |
|---|---|---|---|---|---|
| Flat | 1.282 s | 1.185 s | 0.426 s, 96 MB | 0.400 s, 96 MB | 0.325 s, 109 MB |
| Noisy | 1.725 s | 1.605 s | 0.588 s, 97 MB | 0.555 s, 97 MB | 0.350 s, 109 MB |
| Zoom | 1.764 s | 1.677 s | 0.646 s, 100 MB | 0.601 s, 101 MB | 0.405 s, 109 MB |
| Intra | 1.554 s | 1.309 s | 0.443 s, 74 MB | 0.384 s, 76 MB | 0.237 s, 84 MB |
| Zoom, 10 bits | 2.124 s | 2.020 s | 0.730 s, 147 MB | 0.707 s, 146 MB | 0.523 s, 157 MB |
| Grain, 10 bits | 1.561 s | 1.517 s | 0.532 s, 158 MB | 0.518 s, 150 MB | 0.369 s, 164 MB |
| High rate | 4.571 s | 3.860 s | 1.516 s, 198 MB | 1.374 s, 190 MB | 1.778 s, 118 MB |
| Together | 14.581 s | 13.173 s | 4.881 s | 4.539 s | 3.987 s |

## What this says

On x86-64 the seven streams together take 10 % less time on one thread and 7 % less at the
default count; the intra stream and the one of a high rate gain most, 16 % each on one thread.
On aarch64 the lanes are left to the compiler, and weren't timed for this.
