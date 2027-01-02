# H.264 on the processor: what a macroblock asks of its neighbours, 2027-01-02

A macroblock's contexts, predictions and modes read its neighbours' values from the picture's
grids block by block. The idea tested here was to gather them once a macroblock into small
arrays and read those. Where the decoder is measured, the reading itself is cheap; what cost
was finding the neighbour again at each asking in MBAFF frames, which the notes before this
took to be done once. Finding it once takes 5 to 6 % off an MBAFF stream's cycles on one
thread, and its decode by the whole program goes from 1.30 to 1.24 of ffmpeg's wall time.
Gathering the counts of coefficients gives a CAVLC stream 0.5 to 1 % and a CABAC stream
nothing, so CABAC was left as it was, and vectors and references were not gathered: the
numbers below say why. Streams in raster order with CABAC are where they were. Every frame
is the same as before.

## Method

- **Streams.** The three of `2027-01-01-h264-cpu-features.md`: Tears of Steel (Blender
  Foundation, CC BY 3.0) at 1920x800 as a film codes it, with CABAC and with CAVLC, 720
  frames each; and the 1080i MBAFF stream of `2027-01-01-h264-cpu-interlaced.md`, 600 frames
  with CABAC. Beside them that note's progressive stream and field pictures, and Sintel
  (Blender Foundation, CC BY 3.0).
- **Machine.** x86-64, 4 cores without hardware threads, SSE4.2 at most, ffmpeg n9.1, Pieria
  built for glibc in the `rust:1.99-slim-trixie` container.
- **Counts** are the processor's own user-mode cycles and instructions over a whole run of a
  tool that decodes an Annex B stream with the crate on one thread and drops the frames.
  The whole program is `pieria gpu-decode IN -o /dev/null --api cpu` beside `ffmpeg -i IN
  -map 0:v:0 -f rawvideo /dev/null` at default threads, seven rounds with the order moved on
  each round, in builds with every function aligned to 32 bytes and to 64.
  Shares are of 22,000 to 42,000 samples a run, 3,000 a second by cycles, each named by
  the innermost function of the crate it falls in, inlined or not.
- **Layouts.** A build's cycles depend on where its functions land, so each step was built
  twice, with the functions laid out in two orders, and the base and the result in six. Among
  those six the difference between base and result on Sintel ran from -2.1 to +2.2 % a
  layout, where the two means differ by 0.1 %. A step is kept where both its builds gain and
  its instructions fall; a difference under 1 % between two builds is not told from none.
- Before is the commit before the three changes.

## What the lookups cost

Share of a one-thread decode's samples in the functions that find a neighbour, read its
values and write a macroblock's own to the grids. It is an upper bound of what a gathering
could save: the gathering itself has to read and write the same values once.

| | 1080i MBAFF | Film, CABAC | Film, CAVLC |
|---|---:|---:|---:|
| Finding the neighbour: which macroblock, where in the grid | 14.0 % | 3.0 % | 2.1 % |
| Writing vectors, references, counts and modes to the grids | 3.5 % | 2.8 % | 3.3 % |
| Reading vectors and references | 2.5 % | 1.6 % | 1.8 % |
| Reading what CABAC's contexts of motion and patterns ask | 1.5 % | 1.4 % | |
| Reading counts of coefficients | 1.2 % | 0.8 % | 2.2 % |
| Reading intra modes | 0.3 % | 0.4 % | 0.6 % |
| All | 23.0 % | 10.0 % | 9.9 % |

The 1080i stream's sample is of the build before the last intra change, which none of these
functions were part of. In raster order the rows are spread over some forty functions, none
above 0.8 %.

Finding the neighbour stood out in the MBAFF stream, and one function in it: 6.1 % of the
decode in the lookup of a macroblock's side among pairs of its own kind. It worked the
macroblock's column and row and the other pair's top macroblock out by division at each
asking, a dozen or more times a macroblock.

## What changed

**An MBAFF macroblock's four sides are found once** (`picture/plain.rs`). Among pairs of its
own kind the macroblocks to the left, above and above to either side are found at the first
asking for a macroblock and slice, by the macroblock's own column and row with no division,
and kept in cells of their own; asking again reads one. The row of the blocks above follows
from the macroblock's row. 1080i stream, cycles in the two builds, two runs each:

| | Before | After | |
|---|---:|---:|---:|
| First build | 39.60, 39.96 G | 37.82, 37.78 G | -5.0 % |
| Second build | 39.27, 39.15 G | 38.03, 38.20 G | -2.8 % |
| Instructions | 71.90 G | 70.30 G | -2.2 % |

**A pair's sides are kept while its kind stands, and its place is stepped to**
(`slice/pairs.rs`, `picture/place.rs`). A pair's kind is set as inferred and again as read,
and each setting dropped what was kept; now only a changed kind does. The column and row of
the macroblock being decoded follow from the one before also down, up and across a pair,
where they were divided out each macroblock. Over the change before:

| | Before | After | |
|---|---:|---:|---:|
| First build | 38.26, 38.14 G | 37.57, 37.34 G | -1.9 % |
| Second build | 38.10, 38.26 G | 38.14, 38.02 G | -0.3 % |
| Instructions | 69.97 G | 69.62 G | -0.5 % |

**A CAVLC macroblock's neighbouring counts are gathered once** (`residual/counts.rs`,
`cavlc/mb.rs`). The reader gathers the counts left of the macroblock and above it into an
array around its own, reads each block's two for `nC` at fixed steps there, and writes the
macroblock's counts to the grid at its end. Luma counts are gathered only for a macroblock
with luma blocks coded, chroma counts only for one with chroma AC blocks. The code after
the gathering is one for frames, fields and MBAFF frames. The CAVLC film:

| | Before | After | |
|---|---:|---:|---:|
| First build | 20.56, 20.60 G | 20.48, 20.57 G | -0.3 % |
| Second build | 20.68, 20.72 G | 20.65, 20.51 G | -0.6 % |
| Instructions | 40.89 G | 40.23 G | -1.6 % |

Another pass over the same builds gave 1.2 and 1.3 %, two earlier forms of the change 0.5
to 2.4 %, and the whole program below 0.9 and 1.1 %: between 0.5 and 1 %, at the edge of
what the method tells, and on the same side every time.

The CAVLC slices' loop, smaller after this, was then made part of its caller by the
compiler, which moved what is laid out around the CABAC slices' too: 0.1 to 0.2 % more
instructions for CABAC streams in raster order. It is kept a function of its own
(`slice.rs`), and their instructions are the base's again.

## Together

One thread, cycles as the mean of two runs in each of two builds, and instructions:

| | Before | After | | Instructions |
|---|---:|---:|---:|---:|
| 1080i MBAFF | 39.85, 39.41 G | 37.51, 37.41 G | -5.9, -5.1 % | 71.90 to 69.95 G |
| Film, CAVLC | 20.58, 20.70 G | 20.53, 20.58 G | -0.3, -0.6 % | 40.89 to 40.23 G |
| Field pictures, CAVLC | 9.23, 9.22 G | 9.19, 9.21 G | -0.4, -0.1 % | 18.72 to 18.57 G |
| Progressive 1080p | 29.64, 29.61 G | 29.57, 29.75 G | -0.2, +0.5 % | 53.41 to 53.43 G |

The two CABAC films in six builds each, as the mean over the six:

| | Before | After | | Each layout | Instructions |
|---|---:|---:|---:|---:|---:|
| Film, CABAC | 25.26 G | 25.34 G | +0.3 % | -0.4 to +1.0 % | 47.94 to 47.96 G |
| Sintel | 16.87 G | 16.88 G | +0.1 % | -2.1 to +2.2 % | 30.92 to 30.92 G |

Streams in raster order with CABAC run the code they ran, but for the wider test of where
the next macroblock lies: 16 million instructions more on the film.

The whole program's decode beside ffmpeg at default threads: median wall time and its
share of ffmpeg's in the same rounds, in the build aligned to 32 bytes and the one to 64.
ffmpeg took 1.87 s, 2.44 s, 2.02 to 2.06 s and 3.18 to 3.21 s.

| | Before | After |
|---|---:|---:|
| Sintel | 1.88 s (1.01), 1.89 s (1.01) | 1.87 s (1.00), 1.87 s (0.99) |
| Film, CABAC | 2.64 s (1.08), 2.66 s (1.09) | 2.64 s (1.08), 2.65 s (1.08) |
| Film, CAVLC | 2.23 s (1.08), 2.22 s (1.10) | 2.20 s (1.07), 2.20 s (1.09) |
| 1080i MBAFF | 4.14 s (1.29), 4.18 s (1.31) | 3.94 s (1.23), 3.96 s (1.25) |

The 1080i decode's cycles over all threads went from 43.90 to 42.11 G and from 44.50 to
42.14 G. Peak memory is within 3 MiB of before in each: 56 to 59 MiB for the films and 87 to
91 for the 1080i stream.

Whole jobs, `pieria transcode` to six-second segments of H.264 beside ffmpeg with libx264
`veryfast`, median wall time and its share of ffmpeg's. The woven and the progressive job
ran three rounds in the two builds. The deinterlaced jobs need the deinterlacer, which is
not in this branch: they ran in one build of the branch that has it, with this crate as it
was and as it is, five rounds and three.

| | ffmpeg | Before | After |
|---|---:|---:|---:|
| 1080i to 720 rows, woven | 8.84 s | 9.71 s (1.10), 9.68 s (1.09) | 9.32 s (1.05), 9.45 s (1.07) |
| 1080p to 720 rows | 8.55 s | 8.61 s (1.01), 8.62 s (1.01) | 8.54 s (1.00), 8.55 s (1.00) |
| 1080i to 720 rows, deinterlaced | 9.80 s | 11.10 s (1.13) | 10.88 s (1.11) |
| 1080i at its own size, deinterlaced | 16.23 s | 15.71 s (0.97) | 15.51 s (0.96) |

Peak memory of the jobs is within 4 MiB of before: 143 to 148 MiB, and 157 and 229 MiB for
the deinterlaced two.


The frames are the same as before on 1 and 5 threads for 3,238 streams, 2,380 of them with
damaged slices. The `h264_cpu` and `h264_deep` fuzz targets ran five minutes each on the
result, 16,357 and 12,458 inputs, with nothing found.

## Tried and dropped

- **CABAC's `coded_block_flag` contexts from the gathered counts,** the same array serving
  both readers: 0.7 % more instructions on the film (47.94 to 48.27 G) and 0.5 and 0.7 %
  more cycles, and on the 1080i stream 0.9 % more cycles in one build and 0.25 % fewer in
  the other. A leaner form, which wrote back only the counts a macroblock set and took the
  left blocks' places from the first, ran 48.31 G. The film codes few blocks a macroblock,
  many of them 8x8, which ask for no neighbour: gathering eight counts and writing sixteen
  back costs such a macroblock more than its few lookups did. In the samples the gathering
  and the writing back took 0.5 % of the decode and the lookups they replaced 0.6 %.
- **The residual's blocks read in a function apart from the one that gathers and writes
  back,** so that one place writes back where reading breaks off: 0.4 % more instructions
  on the CABAC film (47.94 to 48.15 G) and on the progressive stream. The reader's steps now
  sit in the function as it was, and the writing back after it.
- **The sides kept in one cell, read through a function of its own:** 2.2 % more
  instructions on the 1080i stream (71.90 to 73.45 G) for 1.0 to 2.4 % fewer cycles. The
  form kept reads one cell inline.
- **The lookup of a block outside an MBAFF macroblock made part of its callers** where the
  pair lies among its own kind: 0.4 and 1.1 % fewer cycles on the 1080i stream with 0.07 %
  more instructions, while the film, whose code it doesn't touch and whose instructions
  were the same to the million, moved by 0.5 and 1.1 % the other way in the same builds.
  Not told from none.

## Not built: vectors and references gathered

They are the largest value by the table, and a gathering would not reach most of it:

- A macroblock of one partition, skipped or directly predicted asks for each neighbour once:
  A, B and C or D, in one list or in both. Gathered first, the same three or four are read
  once. Only a macroblock split into partitions asks again, for blocks inside itself.
- The functions only split macroblocks run (a partition's vector, the sub-macroblocks, the
  writes of one partition) hold 1.4 % of the film's samples and 2.4 % of the 1080i stream's,
  with a share of the 1.6 and 2.3 % in vector prediction. A gathering that halved all of it
  would give about 1 % and 2 %, which is at this method's edge for the film.
- The counts, the simplest value to gather, gave a third of their bound with CAVLC and none
  with CABAC.

## What is left

The 1080i stream is at 37.5 G cycles where the aim was 34 G and ffmpeg runs 27 G. Finding a
neighbour is still 9 % of its samples, now in many places of 0.1 to 0.3 % each: the test of
whether what is kept is this macroblock's at each asking (1.4 %), a macroblock's record read
whole for its kind or its field flag (1.3 %), the block above to the right and above to the
left found through a function of its own (1.3 %), and the pair's kind looked up once a
macroblock (1.0 %). None is a loop, and each is under what two builds differ by.

More of the same would not pay in raster order: its lookups are direct reads already, and
the 10 % there is the cost of the grids being read and written at all, spread thin. An
MBAFF macroblock that carried its sides with it, in place of asking the picture for them,
would take the test at each asking away; that is a change to every function that takes a
macroblock's place.
