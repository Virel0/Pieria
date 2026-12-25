# AV1 decoding on the processor, samples into the loop filter's lanes, 2026-12-24

`pieria-av1dec` before and after the loop filter took its samples straight from the rows of a
plane, against ffmpeg's AV1 decoding (which is dav1d). The streams, the x86-64 machine (four
cores, SSE4.2, no AVX, five threads), the glibc build and the program are those of
`2026-12-24-av1-cpu-rows.md`, whose decoder is "before".

What changed: the filter's eight lanes of 16 bits were loaded from an array that each row's
eight samples were first widened into, a sample at a time, and stored through one the same
way. With SSE4.1 the lanes now load eight bytes of a row widened in the register, and store
them narrowed from it; rows of 16-bit samples load and store as they are. In the stream of
intra frames those copies were 5 % of the time on one thread, by samples of the program
counter. The plain Rust twin goes through the arrays as before.

## Results

Load average below 1 as the runs began, the decoders taking turns; median wall time of eleven
runs, median processor time and largest peak memory. The short stream of a high rate, of five
runs:

| | Before | After | ffmpeg |
|---|---|---|---|
| Flat | 1.055 s, 3.94 s, 65 MB | 1.050 s, 3.94 s, 64 MB | 0.973 s, 2.06 s, 110 MB |
| Noisy | 1.326 s, 4.98 s, 68 MB | 1.301 s, 4.88 s, 66 MB | 1.048 s, 2.53 s, 110 MB |
| Zoom | 1.419 s, 5.40 s, 66 MB | 1.397 s, 5.35 s, 67 MB | 1.252 s, 2.76 s, 110 MB |
| Intra | 1.019 s, 3.99 s, 45 MB | 0.979 s, 3.82 s, 42 MB | 0.606 s, 2.06 s, 86 MB |
| Zoom, 10 bits | 1.828 s, 7.03 s, 109 MB | 1.828 s, 7.04 s, 109 MB | 1.670 s, 3.76 s, 158 MB |
| Grain, 10 bits | 1.344 s, 5.19 s, 132 MB | 1.349 s, 5.20 s, 130 MB | 1.006 s, 2.77 s, 167 MB |
| High rate, short | 1.236 s, 3.82 s, 109 MB | 1.252 s, 3.83 s, 102 MB | 1.768 s, 2.41 s, 115 MB |
| The six long ones | 7.99 s | 7.90 s | 6.55 s |
| Their processor time | 30.51 s | 30.22 s | 15.94 s |

## What this says

The six long streams take 1.1 % less wall time and 0.9 % less processor time; the stream of
intra frames 3.9 % less wall time. The streams of 10 bits, whose samples were 16-bit numbers
already, and the one of a high rate are within 1.3 % either way. Memory is within ffmpeg's on
each.
