# AV1 decoding on the processor, signs and saved motion, 2026-12-24

`pieria-av1dec` before and after signs were read and applied with less work, against ffmpeg's
AV1 decoding (which is dav1d).

The streams and the x86-64 machine (four cores, SSE4.2, no AVX, five threads) are those of
`2026-12-24-av1-cpu-memory.md`, the program reads a stream a unit at a time as there, and
"before" is the decoder of `2026-12-24-av1-cpu-interpolation.md`.
The measure is now the six streams four times over in one file, at the default thread count,
where ffmpeg's start-up weighs less.

What changed:

1. A symbol of one bit leaves about half of the range, so how far to shift comes from the
   range's top two bits, not from a search for its first set bit.
2. A coefficient takes its sign without a branch, which no processor could foresee.
3. What a frame keeps of its motion is worked out once for each run of 8x8 places in a row that
   are of the same block.

## Results

Load average below 1 as the runs began, the decoders taking turns; median wall time of five runs
and largest peak memory, and the processor time of the six together:

| | Before | After | ffmpeg |
|---|---|---|---|
| Flat | 1.074 s, 68 MB | 1.048 s, 69 MB | 0.975 s, 110 MB |
| Noisy | 1.408 s, 73 MB | 1.393 s, 70 MB | 1.048 s, 110 MB |
| Zoom | 1.571 s, 71 MB | 1.553 s, 71 MB | 1.249 s, 110 MB |
| Intra | 1.055 s, 50 MB | 1.059 s, 50 MB | 0.606 s, 86 MB |
| Zoom, 10 bits | 1.961 s, 122 MB | 1.933 s, 116 MB | 1.680 s, 161 MB |
| Grain, 10 bits | 1.375 s, 146 MB | 1.363 s, 145 MB | 1.009 s, 164 MB |
| High rate, short | 1.294 s, 104 MB | 1.266 s, 106 MB | 1.769 s, 115 MB |
| The six long ones | 8.44 s | 8.35 s | 6.57 s |
| Their processor time | 30.65 s | 30.22 s | 15.96 s |

## What this says

The six long streams take 1.1 % less wall time and 1.4 % less processor time, and the one of a high
rate 2.2 % and 3.6 %. Memory is within ffmpeg's on each.

Reading the symbols of four is still the largest item, at some 15 % of the processor time, and
four other ways to do it were tried, none of which gained: finding the symbol with three products
in general registers, with the entries loaded apart (1.2 % slower) or at once (2.3 % slower);
its number from a mask of the lanes and not a search for the first bit (1.7 % slower); and
shifts the compiler needn't bound (no difference).
