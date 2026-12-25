# AV1 decoding on the processor, intra prediction along the edges, 2026-12-24

`pieria-av1dec` before and after its intra predictors were written over rows, against ffmpeg's
AV1 decoding (which is dav1d). The streams, the x86-64 machine (four cores, SSE4.2, no AVX, five
threads), the glibc build and the program are those of `2026-12-24-av1-cpu-rows.md`, and
"before" is the decoder of `2026-12-24-av1-cpu-edges.md`.

The predictors were the specification's listings, which work out each sample from its place:
where it reads the edges, and for the directional ones its base and its shift. By samples of the
program counter they took 11 % of the time of the stream of intra frames on one thread, and 3 %
over the six streams.

What changed, in plain Rust:

1. The smooth, Paeth and DC predictors go over a row of the block and the samples above it
   together, with the row's left sample and weight taken once.
2. A directional predictor takes a row's samples from the edge above, where they lie side by
   side, with the row's shift; places past the edge's end are filled with its last sample. An
   angle that reads both edges finds where a row changes from the left edge to the one above.
   One that reads the left edge alone finds each column's place and shift once for the block.
3. The edges are gathered a row and a column at a time.

## Results

Load average below 1 as the runs began, the decoders taking turns; median wall time of eleven
runs, median processor time and largest peak memory. The short stream of a high rate, of five
runs:

| | Before | After | ffmpeg |
|---|---|---|---|
| Flat | 1.060 s, 3.94 s, 63 MB | 1.044 s, 3.90 s, 64 MB | 0.972 s, 2.06 s, 110 MB |
| Noisy | 1.297 s, 4.88 s, 67 MB | 1.289 s, 4.86 s, 68 MB | 1.052 s, 2.53 s, 110 MB |
| Zoom | 1.398 s, 5.35 s, 68 MB | 1.395 s, 5.33 s, 66 MB | 1.249 s, 2.75 s, 110 MB |
| Intra | 0.978 s, 3.83 s, 43 MB | 0.929 s, 3.63 s, 42 MB | 0.606 s, 2.06 s, 84 MB |
| Zoom, 10 bits | 1.827 s, 7.05 s, 111 MB | 1.820 s, 7.01 s, 111 MB | 1.672 s, 3.76 s, 161 MB |
| Grain, 10 bits | 1.348 s, 5.20 s, 131 MB | 1.342 s, 5.18 s, 131 MB | 1.010 s, 2.78 s, 167 MB |
| High rate, short | 1.245 s, 3.83 s, 103 MB | 1.242 s, 3.80 s, 106 MB | 1.763 s, 2.41 s, 116 MB |
| The six long ones | 7.91 s | 7.82 s | 6.56 s |
| Their processor time | 30.23 s | 29.90 s | 15.94 s |

## What this says

The six long streams take 1.1 % less wall time and 1.1 % less processor time; the stream of
intra frames 5.0 % less wall time. Memory is within ffmpeg's on each.

Over this change and the two before it the six streams went from 8.24 s to 7.82 s, 5.1 % less,
at the processor time they had. ffmpeg is still ahead by 19 %, at half the processor time: what
is left is the count of instructions, spread over reading, reconstruction, prediction and the
filters with no part of it above a few percent.
