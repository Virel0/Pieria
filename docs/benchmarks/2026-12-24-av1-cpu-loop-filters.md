# AV1 decoding on the processor, loop filters, 2026-12-24

`pieria-av1dec` before and after the loop filter and more of CDEF went to SSE4.1, against
ffmpeg's AV1 decoding (which is dav1d). The streams, machine, programs and ways of running them are those of
`2026-12-24-av1-cpu-threads.md`, and "before" is the decoder of
`2026-12-24-av1-cpu-transforms.md`.

What changed:

1. Deblocking filters eight places of an edge at once, in SSE4.1.
2. CDEF filters samples of 8 bits as bytes, sixteen at a time, and sums the costs of the
   directions in SSE4.1.
3. The rows CDEF reads around a block are held as the picture's own kind of sample.


## Results

x86-64 (four cores, SSE4.2, no AVX), load average below 1 as each set of runs began, median
wall time of five runs (three on one thread) and largest peak memory:

| | One thread, before | after | Default threads, before | after | ffmpeg |
|---|---|---|---|---|---|
| Flat | 1.185 s | 1.167 s | 0.400 s, 96 MB | 0.392 s, 97 MB | 0.325 s, 109 MB |
| Noisy | 1.605 s | 1.454 s | 0.555 s, 97 MB | 0.478 s, 96 MB | 0.350 s, 109 MB |
| Zoom | 1.677 s | 1.586 s | 0.601 s, 101 MB | 0.545 s, 101 MB | 0.405 s, 109 MB |
| Intra | 1.309 s | 1.086 s | 0.384 s, 76 MB | 0.320 s, 73 MB | 0.237 s, 84 MB |
| Zoom, 10 bits | 2.020 s | 1.949 s | 0.707 s, 146 MB | 0.662 s, 147 MB | 0.523 s, 157 MB |
| Grain, 10 bits | 1.517 s | 1.361 s | 0.518 s, 150 MB | 0.465 s, 162 MB | 0.369 s, 164 MB |
| High rate | 3.860 s | 3.866 s | 1.374 s, 190 MB | 1.369 s, 184 MB | 1.778 s, 118 MB |
| Together | 13.173 s | 12.469 s | 4.539 s | 4.231 s | 3.987 s |

## What this says

On x86-64 the seven streams together take 5 % less time on one thread and 7 % less at the
default count. The intra stream gains most, 17 %. The stream of a high rate, whose time goes to
reading, gains nothing.
