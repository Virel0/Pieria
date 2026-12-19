# H.264 decoding on the processor: predicted blocks through windows, 2026-12-19

Four steps on inter prediction's work around its filters in the processor's H.264 decoding
(`docs/decisions/h264-cpu-decoder.md`) in one pull request, after
`2026-12-19-h264-cpu-deblock-bytes.md` and `2026-12-19-h264-cpu-cabac-bins.md` and found with
the same instruction profile, each giving the same pictures. That work (fetching a block's
reference samples, copying a block at a whole-sample vector, writing the predicted block to
the picture, weighting), with the chroma filter compiled into it, was 14 % of the 1080p High
stream's instructions, 23 % of the 720p stream's and 31 % of the clean 1080p stream's, whose
blocks are mostly predicted and seldom carry a residual.

- **A block copied straight from its reference.** A block predicted from one picture at a
  whole-sample vector, with no weights or weights that change nothing, is the reference's own
  samples (8-246, 8-266 at fraction 0). It was copied to a prediction, row by row with each
  row checked against the plane, and from there to the picture the same way. It is now copied
  from the reference's rows to the picture's (`simd::copy`), where the reference's plane is
  held whole and the block lies inside it. A block's two references are looked up before
  either is predicted from, so that whether it has one or two, and its weights, are known
  first.
- **A predicted block written through a window of the plane** (`simd::put`,
  `simd::put_mean`): the rows it goes to are checked to lie in the plane once
  (`simd::window::Window`, as `docs/decisions/simd.md` allows for rows of a plane written in
  place), where each row was cut from what was left of the plane with two comparisons. These
  have no instructions of their own: a row is an array the compiler loads and stores whole,
  and a row of 16's means are one rounding average. A narrower row's means, which the compiler
  worked a sample at a time, are worked as one 64-bit number: `(a | b) - ((a ^ b) >> 1)` is the
  mean rounded up, and the shift's bits are kept from crossing into the sample below.
- **A window over a plane that is only read** (`Window::over`): the same type and the same
  check, borrowing the plane to read. A reference's rows are read through it for the copies
  above, and for a block at a whole-sample vector that another prediction is averaged or
  weighted with (`simd::lift`).
- **Weighted prediction in vector registers** (8-271 to 8-273; `simd::put_mixed`, SSE2 and
  NEON). Each sample was weighted in 32-bit arithmetic one at a time, or by a 32-bit multiply
  the compiler put together from two instructions where it could. A sample of each prediction
  now sits side by side as a pair of 16-bit numbers; one multiply-and-add takes the pair by the
  pair of weights into a 32-bit lane, which holds any two products of a sample and a 16-bit
  weight; then the rounding, the shift and the offset as the formulas have them, and two
  saturating narrowings, which clip as `Clip1` does. One prediction alone is the same with the
  other's weight 0. The twin does the same a sample at a time, and the tests show it gives
  the formulas' numbers. Weights past 16 bits, a `logWD` past 15 or offsets past 21 bits,
  which the syntax can't give, keep the scalar code. A narrow block's rows are read as the
  samples the block has, not the eight a register's half holds: a load wider than the stores
  that wrote the samples waits for them.

## Method

As `2026-12-19-h264-cpu-deblock-bytes.md`: the same five streams, commands and machines, the
x86-64 binaries linked against glibc. "Before" is `main` with that note's and
`2026-12-19-h264-cpu-cabac-bins.md`'s changes. Instructions and cycles are one run each on one
thread on the 4-core machine, which counts them; wall times there are means over three fresh
copies of each binary, and on the 16-thread machine medians of five rounds.

## The change

One thread on the 4-core machine:

| | 720p Main CAVLC | 1080p High | clean 1080p | 1080i MBAFF | 1080i fields |
|---|---|---|---|---|---|
| instructions before | 13.16 G | 43.87 G | 17.43 G | 47.11 G | 28.20 G |
| instructions after | 12.80 G | 43.28 G | 16.04 G | 47.05 G | 27.92 G |
| | -2.8 % | -1.3 % | -8.0 % | -0.1 % | -1.0 % |
| cycles before | 6.53 G | 23.13 G | 8.59 G | 23.98 G | 13.16 G |
| cycles after | 6.55 G | 23.22 G | 8.14 G | 24.06 G | 13.14 G |

Each step's part of that could not be counted apart for all five, as they were built on one
another; from static builds, as a share of the count before: the copies, the windows and the
weighting together take 2.5 %, 1.4 %, 6.9 %, 0.2 % and 1.1 % off the five streams, and
reading a block at a whole-sample vector through a window when it is to be averaged, with the
references looked up first, a further 0.2 % of the 720p stream and 1.0 % of the clean one.

Wall time, with processor time in brackets and peak memory, before and after, beside ffmpeg:

| 4 cores | 720p Main CAVLC | 1080p High | clean 1080p | 1080i MBAFF | 1080i fields |
|---|---|---|---|---|---|
| before, 1 thread | 2,272 ms (2,247), 19.8 MiB | 8,022 ms (7,967), 36.5 MiB | 3,006 ms (2,977), 35.6 MiB | 8,490 ms (8,442), 37.4 MiB | 4,586 ms (4,555), 33.5 MiB |
| after, 1 thread | 2,269 ms (2,245), 19.7 MiB | 8,092 ms (8,043), 36.6 MiB | 2,849 ms (2,823), 35.9 MiB | 8,480 ms (8,428), 37.2 MiB | 4,596 ms (4,563), 32.7 MiB |
| ffmpeg, `-threads 1` | 1,285 ms (1,510), 76.1 MiB | 4,900 ms (5,355), 95.8 MiB | 1,677 ms (2,210), 89.7 MiB | 5,196 ms (5,490), 96.3 MiB | 2,694 ms (2,935), 96.7 MiB |
| before, default | 706 ms (2,725), 34.0 MiB | 2,398 ms (9,307), 66.2 MiB | 1,029 ms (3,922), 67.4 MiB | 2,385 ms (9,260), 75.1 MiB | 1,346 ms (5,252), 57.6 MiB |
| after, default | 714 ms (2,743), 33.9 MiB | 2,434 ms (9,383), 66.6 MiB | 985 ms (3,783), 70.9 MiB | 2,384 ms (9,230), 74.8 MiB | 1,358 ms (5,275), 55.4 MiB |
| ffmpeg, default | 551 ms (1,740), 100.4 MiB | 1,673 ms (5,800), 156.4 MiB | 763 ms (2,580), 154.0 MiB | 1,725 ms (5,765), 144.0 MiB | 970 ms (3,225), 124.9 MiB |

| 16 threads | 720p Main CAVLC | 1080p High | clean 1080p | 1080i MBAFF | 1080i fields |
|---|---|---|---|---|---|
| before, 1 thread | 659 ms (650), 19.2 MiB | 2,735 ms (2,720), 36.2 MiB | 863 ms (850), 35.1 MiB | 3,012 ms (3,000), 36.8 MiB | 1,459 ms (1,450), 32.0 MiB |
| after, 1 thread | 658 ms (650), 19.2 MiB | 2,774 ms (2,760), 36.1 MiB | 837 ms (830), 35.1 MiB | 3,035 ms (3,020), 36.8 MiB | 1,453 ms (1,440), 32.2 MiB |
| ffmpeg, `-threads 1` | 391 ms (420), 53.9 MiB | 2,082 ms (2,170), 97.5 MiB | 583 ms (660), 91.1 MiB | 2,470 ms (2,540), 99.9 MiB | 934 ms (1,000), 98.3 MiB |
| before, default | 102 ms (1,150), 67.8 MiB | 358 ms (4,200), 137.8 MiB | 179 ms (1,540), 138.1 MiB | 493 ms (3,850), 159.8 MiB | 191 ms (2,550), 115.5 MiB |
| after, default | 103 ms (1,160), 67.5 MiB | 363 ms (4,260), 137.9 MiB | 175 ms (1,500), 135.0 MiB | 499 ms (3,880), 159.2 MiB | 191 ms (2,550), 116.3 MiB |
| ffmpeg, default | 83 ms (790), 163.7 MiB | 291 ms (3,190), 294.5 MiB | 150 ms (1,280), 266.6 MiB | 361 ms (3,120), 228.6 MiB | 147 ms (1,610), 222.8 MiB |

The clean 1080p stream takes 5.2 % less time on one thread and 4.3 % less at default threads on
the 4-core machine, and 3.0 % and 2.2 % less on the 16-thread one. The other four streams'
times are within 1.5 % of what they were, either way, though they run 0.1 to 2.8 % fewer
instructions: that is inside what copies of one binary give here (below), and eight copies of
each binary on the two streams that looked slower show no difference that stands out of it. Frames are identical before and after on both machines, at one thread and at
default threads.

## How far a binary's place in memory moves its time

Copies of one binary, the same file byte for byte, don't take the same time on the 4-core
machine. Eight fresh copies of `main`'s ran the 1080p High stream on one thread in 8,002 to
8,924 ms (mean 8,179), and eight of this change's in 8,027 to 8,588 ms (mean 8,217); a copy
repeats its own time within 0.3 %. On the 720p stream the eight ran in 2,257 to 2,302 ms (mean
2,276) and in 2,258 to 2,326 ms (mean 2,292). Where the code lands in the binary matters as
much: two static builds of this change that differ by one module's place in the source, with
the same instructions to one part in a hundred thousand, ran the 1080p High stream in 25.83 G
cycles (25.90 G an hour before) and in 23.07 G, and `main` built with every function aligned
to 32 bytes runs the same instructions in 6.6 % more cycles on that stream, with loops aligned
to 64 bytes in 2.6 % more (one run each).

So the tables' means over three copies still move by a few per cent from session to session,
and a difference of that size between two builds' wall times says little by itself. The
instruction counts are exact, and the tables give both.

## What is left

At default threads Pieria takes 1.17 to 1.38 times ffmpeg's wall time on the 16-thread machine
and 1.29 to 1.46 times on the 4-core one, with less peak memory (68 to 159 MiB against 164 to
295, and 34 to 75 against 100 to 156): the speed rule (`docs/decisions/speed-and-memory.md`)
is not met.

The same functions were 13 % of the 1080p High stream's instructions, 21 % of the 720p stream's
and 26 % of the clean stream's with the first three steps (profiled before the last two): what
a block needs before any sample is read (its references, its weights, where it lies) is most
of what is left outside the filters, spread over many lines.
