# H.264 on the processor: what each feature costs beside ffmpeg, 2027-01-01

Every H.264 stream measured costs Pieria about 1.4 times ffmpeg's cycles on one thread of a
four-core x86-64 machine without AVX. ffmpeg's library there has no names in it, so where it
spends them can't be read off it; whole-process counts on streams that differ in one feature
say instead. Intra macroblocks came out furthest over ffmpeg, and one change to them is kept:
1.0 % fewer cycles on a film. The rest is spread evenly, and nothing else tried reached 1 %.

## Method

- **Streams.** 240 pictures of Tears of Steel (Blender Foundation, CC BY 3.0) at 1920x800,
  coded by libx264 thirteen ways with the deblocking filter off in the stream, so neither
  decoder runs it: one reference, 16x16 partitions, no B pictures and CABAC at `-crf 22` unless
  the row says otherwise.
- **Counts** are the processor's own user-mode cycles over a whole run on one thread: `ffmpeg
  -threads 1 -f null`, less the 0.19 G it takes to start with no input, and a tool that decodes
  the stream with the crate and drops the frames. A feature's cost is the difference between
  two streams over the macroblocks that differ, so the rows are estimates, within what the
  encoder's other choices moved.
- The three streams of the other notes of this day: Sintel and Tears of Steel as films code
  them, and the 1080i MBAFF stream.

## Cost by feature

Cycles a macroblock:

| Feature | Pieria | ffmpeg | Ratio |
|---|---:|---:|---:|
| All intra, 4x4 and 16x16, 13 coefficients a macroblock | 7,319 | 4,265 | 1.72 |
| All intra, 8x8 and 16x16, 14 coefficients | 6,230 | 3,840 | 1.62 |
| Split into 16x8, 8x16 or 8x8, over 16x16 | 2,020 | 1,086 | 1.86 |
| P 16x16, coded, quarter sample | 5,380 | 4,070 | 1.32 |
| Each further coefficient with CABAC | 236 | 185 | 1.28 |
| CABAC over CAVLC | 991 | 841 | 1.18 |
| Skipped in a P picture | 774 | 671 | 1.15 |
| Four references over one | 395 | 360 | 1.10 |
| B pictures, a whole stream | 4,390 | 3,210 | 1.37 |

The encoder used no weighted prediction where it was allowed to, and quarter against whole
samples came out near 1.14 but with a third more bits on one side.

In instructions the deblocking filter is level with ffmpeg's, 2,070 a macroblock against 2,016
on Tears of Steel, and CABAC costs both about the same over CAVLC, 1,630 against 1,493. Outside
those Pieria runs 1.7 to 1.9 times ffmpeg's instructions: 7,500 against 4,000 a macroblock on
the CAVLC film.

## What changed

**An intra block is predicted, its residual added and the block written once** (`intra.rs`,
`recon.rs`). A 4x4 or 8x8 block was predicted into the picture, read back for its residual and
written again; its neighbours were read a sample at a time, and its rows written with the
plane's length asked about for each. The prediction is now an array, the residual is added to
it there, and the block is written through a window checked once. The samples above a block are
read as one array, and the 8x8 reference filter takes its three samples from three places of a
line.

One thread, cycles, before and after:

| | Before | After | |
|---|---:|---:|---:|
| All intra, 8x8 | 8.96 G | 8.61 G | -4.0 % |
| All intra, 4x4 | 10.44 G | 10.14 G | -2.9 % |
| Progressive 1080p, 12 Mbit/s | 29.86 G | 29.53 G | -1.1 % |
| Tears of Steel | 25.37 G | 25.12 G | -1.0 % |
| 1080i MBAFF | 39.63 G | 39.40 G | -0.6 % |
| Sintel | 16.81 G | 16.77 G | -0.2 % |

The frames are the same as before on 1 and 5 threads for 3,238 streams.

`gpu-decode --api cpu` beside ffmpeg at default threads, seven rounds with the order moved on
each round, median wall time and its share of ffmpeg's; before is the change's parent:

| | ffmpeg | Before | After |
|---|---:|---:|---:|
| Sintel | 1.88 s | 1.88 s (1.00) | 1.88 s (1.00) |
| Tears of Steel, CABAC | 2.43 s | 2.65 s (1.09) | 2.64 s (1.09) |
| Tears of Steel, CAVLC | 2.02 s | 2.24 s (1.11) | 2.22 s (1.10) |
| 1080i MBAFF | 3.17 s | 4.14 s (1.31) | 4.10 s (1.29) |

The 1080i job to 720 rows takes 9.59 s against ffmpeg's 8.82, 1.09 of it. Peak memory is within
1 MiB of the change's parent in each: 57 or 58 MiB for the films and 90 for the 1080i stream.

## Tried and dropped

- **Motion compensation's setup.** It is about 700 of Tears of Steel's 11,171 instructions a
  macroblock, over some 60 lines with none above 81; a quarter of motion compensation's cycles
  is loads waiting for reference samples. No change there was found worth 1 %.
- **Frames' deblocking through one routine an edge,** as MBAFF's now goes: 2 % more instructions
  and 0.8 % more cycles on Tears of Steel.
- **The neighbours of an intra block built where they are used,** the function that reads them
  made part of its caller: 3 to 4 % fewer instructions on the all-intra streams, and 1.0 to 1.3
  % more cycles on Sintel, Tears of Steel and the progressive stream, whose code it made
  larger.

- **A build guided by a profile,** recorded on Big Buck Bunny and Sintel and measured on Tears
  of Steel and the 1080i stream: 0 to 4 % slower, with the same frames.
- **A residual block's levels into blocks of a fixed size,** which takes the checks of a place
  out, **and the CABAC engine's registers taken out without the reader they refill from:** 1.3
  % fewer instructions and 0.3 to 0.5 % fewer cycles on the CABAC streams below, 0.9 % more
  instructions and 0.4 % more cycles on the CAVLC one at the high rate.
- **A coded block's significance map and levels in a routine of their own,** for its loops to
  have the registers to themselves: 3.9 % more instructions and 2.3 % more cycles at the high
  rate, 1.6 % more cycles on Tears of Steel.

## A coefficient's cycles

The streams behind the table's row for a further coefficient, the method's coding at `-crf
32` and at `-crf 14`, differ by 28.6 million coefficients with CABAC. What a further
coefficient costs, with its share of its block's flags, transform and sums, on one thread:

| A further coefficient | Pieria | ffmpeg |
|---|---:|---:|
| Cycles | 236 | 185 |
| Instructions | 451 | 301 |
| Branches | 43 | 28 |
| Mispredicted branches | 2.7 | 2.5 |
| Cycles retiring instructions | 113 | 77 |
| Cycles lost to mispredictions | 53 | 50 |
| Cycles waiting on loads and results | 57 | 49 |
| Cycles waiting on instructions to decode | 13 | 10 |

The last four rows are the processor's own split of its slots, four a cycle. The mispredictions
are the bins', which no decoder guesses, and both pay them alike; 36 of the 51 cycles between
the two are instructions. Pieria's 451 are 167 in the engine's bins, at 26 to 30 a bin with
the loop around it, 121 in the block's flags, map and levels around them, and 163 in scaling,
storing, the transform and adding it to the picture. A bin is already as the design asks: both
outcomes worked out and one selected, the registers in locals, a refill of 32 bits every few
bins, and one level written once, scaled.

With CAVLC the same two rates differ by 4.14 G cycles for Pieria and 2.82 G for ffmpeg, 1.47
times, from 9.07 G and 4.76 G instructions and 44 and 37 million mispredicted branches. Here too the codes are read from tables with the bits ahead in a
register, and the difference is instructions all along the block, not one loop.

- **A path of its own for a macroblock predicted whole from one reference,** as the first
  slice of a trial to rebuild the inter macroblocks' path: everything a block's prediction
  settles plane by plane settled once a macroblock, each plane filtered straight to its place.
  On one thread the reconstruction of a P 16x16 macroblock took 5 % fewer cycles (1,377 to
  1,304 on the CAVLC film, 1,455 to 1,376 with CABAC), that of a skipped one 9 %, and the
  macroblock with its reading 2 to 3 % and 7 %, where the trial asked for 15 %. The decoder
  alone took 1.2 % fewer cycles on Sintel and 0.2 to 0.8 % on Tears of Steel, with 1 % fewer
  instructions; the command at default threads took the same cycles on all three films and
  0.8 % more on the 1080i stream, and both jobs the same time. What reading such a macroblock
  could shed besides is about 300 of its 7,000 instructions (a block's count of coefficients
  looked up by block, and stored by block), so the trial stopped there.

## What is left

Intra macroblocks are still 1.56 to 1.66 times ffmpeg's cycles on the all-intra streams. What
they spend beyond the residual's bins: reading a block's neighbours (820 instructions a
macroblock where blocks are 8x8), its prediction modes and theirs around it (about 700), and
scalar sums where a block has its DC alone.

A split macroblock costs 2,350 instructions more than a 16x16 one where ffmpeg's costs 870
more. It goes on setting up each block's prediction (about 330 instructions a block), writing
each partition's vectors, differences and references to the grids (about 400 a macroblock), and
predicting and reading each partition's vector. None is one loop.

The 1.4 is otherwise even: the same 1.3 to 1.4 for skipped, 16x16 and B macroblocks, for low
and high bit rates. That is the cost of how the decoder is written throughout, checked
indexing and values passed as options and tuples between small functions, more than of any
stage.
