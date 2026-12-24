# AV1 decoding on the processor, what is kept of blocks, 2026-12-24

`pieria-av1dec` before and after each block's values were kept once, against ffmpeg's AV1
decoding (which is dav1d). The streams, machine, programs and ways of running them are those of
`2026-12-24-av1-cpu-threads.md`, and "before" is the decoder of
`2026-12-24-av1-cpu-whole-samples.md`.

What changed:

1. The grid of 4x4 blocks holds 8 bytes a place, the number of the block and the transform
   sizes there. The block's other 34 bytes are kept once, in a list.
2. Values that were written for each 4x4 block without being read later no longer are.
3. The blocks decoded so far, which intra prediction asks for, are bits of a row each.


## Results

x86-64 (four cores, SSE4.2, no AVX), load average below 1 as each set of runs began, median
wall time of five runs (three on one thread) and largest peak memory:

| | One thread, before | after | Default threads, before | after | ffmpeg |
|---|---|---|---|---|---|
| Flat | 1.111 s | 0.901 s | 0.378 s, 94 MB | 0.290 s, 72 MB | 0.325 s, 109 MB |
| Noisy | 1.387 s | 1.170 s | 0.468 s, 97 MB | 0.375 s, 69 MB | 0.350 s, 109 MB |
| Zoom | 1.545 s | 1.335 s | 0.536 s, 102 MB | 0.463 s, 75 MB | 0.405 s, 109 MB |
| Intra | 1.079 s | 0.988 s | 0.318 s, 76 MB | 0.280 s, 50 MB | 0.237 s, 84 MB |
| Zoom, 10 bits | 1.847 s | 1.629 s | 0.630 s, 146 MB | 0.554 s, 118 MB | 0.523 s, 157 MB |
| Grain, 10 bits | 1.320 s | 1.223 s | 0.460 s, 157 MB | 0.411 s, 136 MB | 0.369 s, 164 MB |
| High rate | 3.863 s | 3.749 s | 1.373 s, 191 MB | 1.322 s, 163 MB | 1.778 s, 118 MB |
| Together | 12.152 s | 10.995 s | 4.163 s | 3.695 s | 3.987 s |

## What this says

On x86-64 the seven streams together take 10 % less time on one thread and 11 % less at the
default count, where four processors share the caches, and 20 to 30 MB less memory. The seven
together now take 7 % less time than ffmpeg, but only the flat stream and the one of a high rate
do so alone; the others take 6 to 18 % more.
