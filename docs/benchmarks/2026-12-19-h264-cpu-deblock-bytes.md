# H.264 decoding on the processor: the deblocking filter in bytes and in place, 2026-12-19

Four steps on the deblocking filter of the processor's H.264 decoding
(`docs/decisions/h264-cpu-decoder.md`) in one pull request, after
`2026-12-18-h264-cpu-deblock-in-place.md` and found with the same instruction profile, each
giving the same pictures:

- **The filter at strengths below 4 worked in bytes** (`simd`, SSE2 and NEON). Its sums were
  formed in 16-bit halves: every sample widened, the sums clipped, and the results narrowed
  again, twice over for the 16 lines. They are now taken in the 16 byte lanes themselves. Δ
  (8-470, 8-477) is `(q0 - p0 + 1 + ((p1 - q1) >> 2)) >> 1` before clipping, which two
  halving means and two saturating subtractions give as how far it is above 0 and how far
  below; each part is cut at tC, added to one sample and taken off the other, saturating,
  which is `Clip1`. p1 and q1 (8-479, 8-480) are the mean of p2 and of p0 and q0's mean, kept
  within tC0 of p1. Chroma's filter at bS 4 (8-488) is two means. The lanes a line's tests
  leave out get a tC of 0 and so keep their samples, with no select after. The twin, the
  scalar filter in 16-bit numbers, is unchanged, and the working that shows the two agree for
  tC up to 96 is beside the code; table 8-17 stops at 25. The strong luma filter keeps its
  16-bit sums.
- **Horizontal edges filtered where they lie.** The rows across a horizontal edge are rows of
  the plane, so they go from the plane into registers and the rows that changed go back
  (`simd::luma_along`, `simd::chroma_along`, through `simd::window::Window`, as
  `docs/decisions/simd.md` allows). Before, eight rows were copied into an array, each checked
  against the plane's length, filtered there and six copied back. The filter below strength 4
  doesn't change p2 and q2, which are no longer written. The earlier note measured this step
  as slower by wall time on one copy of the binary; by instructions it is a gain, and the
  timings below agree.
- **An edge's thresholds looked up, and tC0 spread by a multiplication.** α, β and tC0 by
  strength are a table by QP made once for a slice's offsets, where each macroblock worked
  them out three times; and the 16 lanes' tC0 are four table entries, each spread over its
  lanes by one multiplication.
- **The blocks across a macroblock's left and top edges read once** when its strengths are
  worked out: the column to the left and the row above come out of the motion grids together,
  where each block's place in the grids was worked out by itself. Macroblocks with neither
  coefficients nor a difference in motion leave their strengths at 0 without spreading them
  over the edges.

## Method

As `2026-12-18-h264-cpu-rows-and-codes.md`: the same five streams, commands and machines, with
one change: the x86-64 binaries are linked against glibc, built in the `rust:1.99-slim-trixie`
container with the repository's release profile, as the applications' images run them, where
the earlier notes timed static musl builds. The same code takes 2 to 6 % less wall time so at
default threads on both machines. "Before" is `main` with
`2026-12-18-h264-cpu-direct-blocks.md`'s and `2026-12-18-h264-cpu-deblock-in-place.md`'s
changes. Instructions and cycles are one run each on one thread on the 4-core machine, which
counts them; wall times there are means over three fresh copies of each binary, and on the
16-thread machine medians of five rounds.

## The change

One thread on the 4-core machine:

| | 720p Main CAVLC | 1080p High | clean 1080p | 1080i MBAFF | 1080i fields |
|---|---|---|---|---|---|
| instructions before | 13.97 G | 48.11 G | 18.94 G | 52.82 G | 29.41 G |
| instructions after | 13.18 G | 46.39 G | 17.96 G | 51.07 G | 28.31 G |
| | -5.7 % | -3.6 % | -5.2 % | -3.3 % | -3.7 % |
| cycles before | 6.90 G | 24.22 G | 9.11 G | 25.42 G | 13.67 G |
| cycles after | 6.50 G | 23.50 G | 8.68 G | 25.14 G | 13.12 G |

Each step's part of that, in instructions on one thread, as a share of the count before (from
static builds of each step):

| | 720p Main CAVLC | 1080p High | clean 1080p | 1080i MBAFF | 1080i fields |
|---|---|---|---|---|---|
| The filter in bytes, horizontal edges in place | -3.4 % | -2.3 % | -1.0 % | -2.2 % | -2.8 % |
| Thresholds from a table, tC0 by a multiplication | -1.3 % | -1.0 % | -0.7 % | -1.1 % | -0.9 % |
| The blocks across the outer edges read once | -0.9 % | -0.3 % | -3.5 % | | |

Wall time, with processor time in brackets and peak memory, before and after, beside ffmpeg:

| 4 cores | 720p Main CAVLC | 1080p High | clean 1080p | 1080i MBAFF | 1080i fields |
|---|---|---|---|---|---|
| before, 1 thread | 2,406 ms (2,383), 19.7 MiB | 8,584 ms (8,532), 36.8 MiB | 3,185 ms (3,155), 35.6 MiB | 9,080 ms (9,030), 37.9 MiB | 4,797 ms (4,760), 34.3 MiB |
| after, 1 thread | 2,311 ms (2,287), 19.8 MiB | 8,326 ms (8,272), 36.5 MiB | 3,059 ms (3,030), 36.0 MiB | 8,902 ms (8,852), 37.0 MiB | 4,655 ms (4,622), 32.6 MiB |
| ffmpeg, `-threads 1` | 1,295 ms (1,520), 76.2 MiB | 4,894 ms (5,385), 96.2 MiB | 1,685 ms (2,215), 89.6 MiB | 5,197 ms (5,490), 96.0 MiB | 2,695 ms (2,955), 96.0 MiB |
| before, default | 737 ms (2,852), 33.7 MiB | 2,530 ms (9,845), 67.3 MiB | 1,068 ms (4,095), 67.9 MiB | 2,546 ms (9,838), 74.1 MiB | 1,403 ms (5,445), 57.3 MiB |
| after, default | 715 ms (2,760), 35.4 MiB | 2,467 ms (9,558), 67.6 MiB | 1,031 ms (3,973), 71.2 MiB | 2,489 ms (9,663), 74.2 MiB | 1,363 ms (5,313), 57.4 MiB |
| ffmpeg, default | 536 ms (1,730), 101.3 MiB | 1,680 ms (5,820), 156.7 MiB | 774 ms (2,595), 153.2 MiB | 1,680 ms (5,755), 143.2 MiB | 948 ms (3,225), 122.8 MiB |

| 16 threads | 720p Main CAVLC | 1080p High | clean 1080p | 1080i MBAFF | 1080i fields |
|---|---|---|---|---|---|
| before, 1 thread | 710 ms (700), 19.3 MiB | 2,853 ms (2,840), 36.2 MiB | 917 ms (910), 35.1 MiB | 3,167 ms (3,160), 36.8 MiB | 1,508 ms (1,490), 32.3 MiB |
| after, 1 thread | 678 ms (670), 19.5 MiB | 2,797 ms (2,790), 36.2 MiB | 892 ms (880), 35.1 MiB | 3,121 ms (3,110), 36.6 MiB | 1,491 ms (1,480), 32.3 MiB |
| ffmpeg, `-threads 1` | 391 ms (420), 52.8 MiB | 2,087 ms (2,180), 97.5 MiB | 579 ms (660), 91.1 MiB | 2,475 ms (2,540), 100.2 MiB | 936 ms (1,000), 98.0 MiB |
| before, default | 108 ms (1,210), 69.1 MiB | 375 ms (4,370), 138.4 MiB | 185 ms (1,570), 132.5 MiB | 524 ms (4,090), 159.1 MiB | 199 ms (2,620), 114.1 MiB |
| after, default | 105 ms (1,170), 69.0 MiB | 369 ms (4,340), 141.0 MiB | 181 ms (1,550), 135.5 MiB | 516 ms (4,050), 160.0 MiB | 195 ms (2,590), 113.5 MiB |
| ffmpeg, default | 86 ms (800), 162.3 MiB | 298 ms (3,190), 288.7 MiB | 147 ms (1,290), 257.2 MiB | 362 ms (3,110), 231.5 MiB | 150 ms (1,620), 222.8 MiB |

One thread takes 2.0 to 4.0 % less time on the 4-core machine and 1.1 to 4.5 % less on the
16-thread one; at default threads 2.3 to 3.5 % and 1.5 to 2.8 % less. Frames are identical
before and after on both machines, at one thread and at default threads.

## What is left

At default threads Pieria takes 1.22 to 1.43 times ffmpeg's wall time on the 16-thread machine
and 1.33 to 1.48 times on the 4-core one, with less peak memory (69 to 160 MiB against 162 to
289, and 35 to 74 against 101 to 157): the speed rule (`docs/decisions/speed-and-memory.md`)
is not met. On one thread it runs 2.1 to 2.3 times ffmpeg's instructions.

The deblocking filter with its strengths is now 17 % of the 720p stream's instructions and
11 % of the 1080p High stream's, spread thin: no line of it holds 1 %. CABAC residual blocks
are a third of the 1080p High stream and nearly half of the MBAFF one.

## Tried and dropped

- **A whole-row comparison before the strengths' outer edges**, to leave them out where the
  motion continues across: 1.8 % fewer instructions on the clean stream and 0.4 % more on
  720p, where it mostly fails. Reading the row and the column once gave more on both.
