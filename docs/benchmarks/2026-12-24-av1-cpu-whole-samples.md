# AV1 decoding on the processor, whole-sample motion, 2026-12-24

`pieria-av1dec` before and after blocks that move by whole samples were copied, against
ffmpeg's AV1 decoding (which is dav1d). The streams, machine, programs and ways of running them are those of
`2026-12-24-av1-cpu-threads.md`, and "before" is the decoder of
`2026-12-24-av1-cpu-loop-filters.md`.

What changed:

1. A block predicted from one reference at whole samples both ways, with nothing blended in, is
   copied to the picture row by row, without the 16-bit predictions between.
2. The SSE4.1 interpolation filters across and down are apart, each with its own order of
   loads, and the one down keeps the pairs of rows it has joined.


## Results

x86-64 (four cores, SSE4.2, no AVX), load average below 1 as each set of runs began, median
wall time of five runs (three on one thread) and largest peak memory:

| | One thread, before | after | Default threads, before | after | ffmpeg |
|---|---|---|---|---|---|
| Flat | 1.167 s | 1.111 s | 0.392 s, 97 MB | 0.378 s, 94 MB | 0.325 s, 109 MB |
| Noisy | 1.454 s | 1.387 s | 0.478 s, 96 MB | 0.468 s, 97 MB | 0.350 s, 109 MB |
| Zoom | 1.586 s | 1.545 s | 0.545 s, 101 MB | 0.536 s, 102 MB | 0.405 s, 109 MB |
| Intra | 1.086 s | 1.079 s | 0.320 s, 73 MB | 0.318 s, 76 MB | 0.237 s, 84 MB |
| Zoom, 10 bits | 1.949 s | 1.847 s | 0.662 s, 147 MB | 0.630 s, 146 MB | 0.523 s, 157 MB |
| Grain, 10 bits | 1.361 s | 1.320 s | 0.465 s, 162 MB | 0.460 s, 157 MB | 0.369 s, 164 MB |
| High rate | 3.866 s | 3.863 s | 1.369 s, 184 MB | 1.373 s, 191 MB | 1.778 s, 118 MB |
| Together | 12.469 s | 12.152 s | 4.231 s | 4.163 s | 3.987 s |

## What this says

On x86-64 the seven streams together take 2.5 % less time on one thread and 1.6 % less at the
default count. The flat, the noisy and the 10-bit zoom streams gain most on one thread, 5 % each;
the intra stream and the one of a high rate gain nothing.
