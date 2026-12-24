# AV1 decoding on the processor, interpolation and warps, 2026-12-24

`pieria-av1dec` before and after its interpolation filters and block warp lost work that
isn't arithmetic, against ffmpeg's AV1 decoding (which is dav1d).

The streams and the x86-64 machine (four cores, SSE4.2, no AVX, five threads) are those of
`2026-12-24-av1-cpu-memory.md`, the program reads a stream a unit at a time as there, and
"before" is the decoder of `2026-12-24-av1-cpu-memory.md`.
The measure is now the six streams four times over in one file, at the default thread count,
where ffmpeg's start-up weighs less.

What changed:

1. The SSE4.1 filters across check once for each eight samples (sixteen of bytes) that all the
   taps' samples are there, not once a tap.
2. The filters down hand each pair of rows on to the sum that takes it next. They looked it up
   in a ring, through a jump that depends on the row.
3. The rows between the two filters aren't set to zero before they are written.
4. The block warp multiplies windows of eight samples, and clamps their places only at the
   reference's edges. It is plain Rust, which the compiler makes multiply-adds of.

## Results

Load average below 1 as the runs began, the decoders taking turns; median wall time of five runs
and largest peak memory, and the processor time of the six together:

| | Before | After | ffmpeg |
|---|---|---|---|
| Flat | 1.096 s, 70 MB | 1.074 s, 68 MB | 0.975 s, 110 MB |
| Noisy | 1.443 s, 71 MB | 1.408 s, 73 MB | 1.048 s, 110 MB |
| Zoom | 1.724 s, 73 MB | 1.571 s, 71 MB | 1.249 s, 110 MB |
| Intra | 1.063 s, 53 MB | 1.055 s, 50 MB | 0.606 s, 86 MB |
| Zoom, 10 bits | 2.104 s, 117 MB | 1.961 s, 122 MB | 1.680 s, 161 MB |
| Grain, 10 bits | 1.400 s, 145 MB | 1.375 s, 146 MB | 1.009 s, 164 MB |
| High rate, short | 1.297 s, 108 MB | 1.294 s, 104 MB | 1.769 s, 115 MB |
| The six long ones | 8.83 s | 8.44 s | 6.57 s |
| Their processor time | 31.91 s | 30.65 s | 15.96 s |

## What this says

The six long streams take 4.4 % less wall time and 3.9 % less processor time. The two that zoom,
where most blocks move by parts of a sample or are warped, gain 9 and 7 %; the intra stream
gains nothing, and neither does the one of a high rate. Memory is within ffmpeg's on each.

Tried and left out, as neither gained anything: reading a sample of each row of the reference
before the filters start, so that rows missing from the caches come together; and writing the
mean of two references directly where both vectors are whole samples.
