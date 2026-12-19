# H.264 decoding on the processor: CAVLC codes and a macroblock's neighbours, 2026-12-19

Seven steps in one pull request on two things the processor's H.264 decoding
(`docs/decisions/h264-cpu-decoder.md`) does for every block: reading a CAVLC residual block's
codes, and finding the blocks left of and above a block for its contexts. Found with the
instruction profile of `2026-12-19-h264-cpu-deblock-bytes.md`, each giving the same pictures.
CAVLC residual blocks were 14 % of the 720p stream's instructions and 29 % of the field
stream's, spread evenly over a block's codes; the searches for neighbouring blocks were 11 %
of the MBAFF stream's.

## Reading a CAVLC block's codes

- **Short `coeff_token` codes found by the next eight bits** (table 9-5). A code was found
  from its count of leading zeros and the four bits after its first one, in a table by both.
  The tokens of eight bits at most are now also in a table by the next eight bits of the
  data, made from the first when compiling; one load finds such a token, and a longer one, or
  none, is still looked up by its zeros. Of all 16-bit patterns, 98 % start with a token of
  eight bits at most.
- **`run_before` with up to six zeros left found by the next three bits** (table 9-10): its
  codes are three bits at most, so a table by three bits holds them all, made from the
  specification's table when compiling, where a longer code or a gap would stop the build.
- **A level's suffix read with its prefix** (9.2.2.1). A short level code is a prefix of at
  most 14 zeros and a one, then a suffix of at most six bits: both are in the 32 bits looked
  at to count the prefix, so the suffix is taken from them and the reader moves past the whole
  code once, where it moved past the prefix and then read the suffix.
- **The reader ahead keeps one count.** The bits held in a register through a block's codes
  were counted, and the position in the data kept beside them, both moved at every code. The
  position is now where the held bits end, which only a refill changes, so passing a code
  shifts the register and moves one count.
- **A level scaled in one form** (8.5.12.1, 8.5.13.1), with whether a block's levels are
  scaled asked once for the block. With `q` for `QP / 6` and `b` 4 for a 4x4 block or 6 for an
  8x8 one, the clauses scale a level `c` by `(c * s + 2^(b - 1 - q)) >> (b - q)` below `q = b`
  and `(c * s) << (q - b)` from it on. Both are `(c * s * 2^(q + 6 - b) + 32) >> 6`: below,
  numerator and denominator are multiplied by the same power of two; from `q = b` on the
  product is a multiple of 64, which the 32 added can't carry past. That is one multiplication
  more and no shift by a count held in a register, where there were two. CABAC's levels are
  scaled by the same code.

## Finding the blocks beside a block

- **The blocks beside a macroblock read from where it is** (`picture/beside.rs`). A block's
  contexts ask for the blocks left of it and above it: CAVLC's `nC` (9.2.1), CABAC's
  `coded_block_flag` (9.3.3.1.1.9), `ref_idx`, `mvd` and `coded_block_pattern` contexts
  (9.3.3.1.1.6, 9.3.3.1.1.7, 9.3.3.1.1.4), and the predicted intra mode (8.3.1.1). Each was a
  search from a location (6.4.11.4): bounds, the macroblock holding it, its slice, and whether
  it is decoded yet. A neighbour inside the block's own macroblock always comes before the
  block and is now read from the grid next to it; one outside is found from the macroblock's
  side. In raster order that is the macroblock to the left or above, and one look at its
  slice; in an MBAFF frame it is the lookup the macroblock already keeps while it is decoded,
  reached without the call and the division by the picture's width the search began with.
- **In an MBAFF frame, a block of the macroblock itself answered with no search** for intra
  prediction's edges and for the neighbours of vector prediction, and the samples left of a
  macroblock asked for once a macroblock where each block on its left side asked again. In
  raster order the search is as short as the shortcut, which is not used there.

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
| instructions after | 12.88 G | 42.93 G | 17.25 G | 44.81 G | 27.16 G |
| | -2.1 % | -2.1 % | -1.1 % | -4.9 % | -3.7 % |
| cycles before | 6.50 G | 23.12 G | 8.59 G | 23.94 G | 13.14 G |
| cycles after | 6.40 G | 22.52 G | 8.45 G | 22.93 G | 12.80 G |

The parts of that, in instructions on one thread as a share of the count before, from static
builds of each state (the rows are states, not single steps: the two halves were built apart
and then together):

| | 720p Main CAVLC | 1080p High | clean 1080p | 1080i MBAFF | 1080i fields |
|---|---|---|---|---|---|
| The CAVLC block's codes (five steps), alone | -1.6 % | -0.6 % | -0.3 % | +0.4 % | -2.7 % |
| The blocks beside a macroblock read from where it is, alone | -0.7 % | -1.5 % | -0.7 % | -2.3 % | -1.2 % |
| Both, with the samples left of an MBAFF macroblock asked for once | -2.3 % | -2.1 % | -1.1 % | -3.5 % | -3.9 % |
| All seven, with an MBAFF macroblock's other blocks taken from the first found | -2.2 % | -2.1 % | -1.1 % | -4.8 % | -3.7 % |

Wall time, with processor time in brackets and peak memory, before and after, beside ffmpeg:

| 4 cores | 720p Main CAVLC | 1080p High | clean 1080p | 1080i MBAFF | 1080i fields |
|---|---|---|---|---|---|
| before, 1 thread | 2,269 ms (2,245), 19.7 MiB | 8,196 ms (8,148), 36.6 MiB | 3,009 ms (2,983), 35.6 MiB | 8,424 ms (8,378), 37.1 MiB | 4,562 ms (4,535), 32.6 MiB |
| after, 1 thread | 2,250 ms (2,228), 19.8 MiB | 7,980 ms (7,928), 36.9 MiB | 2,970 ms (2,943), 35.6 MiB | 8,045 ms (7,998), 37.4 MiB | 4,482 ms (4,452), 33.5 MiB |
| ffmpeg, `-threads 1` | 1,289 ms (1,515), 76.1 MiB | 4,882 ms (5,370), 96.2 MiB | 1,681 ms (2,215), 89.7 MiB | 5,193 ms (5,480), 95.9 MiB | 2,685 ms (2,885), 96.8 MiB |
| before, default | 702 ms (2,717), 33.8 MiB | 2,435 ms (9,465), 66.9 MiB | 1,022 ms (3,938), 71.6 MiB | 2,372 ms (9,217), 75.5 MiB | 1,342 ms (5,237), 58.5 MiB |
| after, default | 701 ms (2,705), 33.8 MiB | 2,374 ms (9,247), 66.9 MiB | 1,013 ms (3,905), 67.8 MiB | 2,287 ms (8,887), 75.3 MiB | 1,321 ms (5,158), 56.7 MiB |
| ffmpeg, default | 538 ms (1,710), 99.4 MiB | 1,644 ms (5,800), 163.1 MiB | 768 ms (2,595), 152.2 MiB | 1,678 ms (5,750), 144.1 MiB | 952 ms (3,225), 127.0 MiB |

| 16 threads | 720p Main CAVLC | 1080p High | clean 1080p | 1080i MBAFF | 1080i fields |
|---|---|---|---|---|---|
| before, 1 thread | 657 ms (650), 19.0 MiB | 2,715 ms (2,700), 36.1 MiB | 864 ms (850), 35.1 MiB | 3,011 ms (3,000), 36.8 MiB | 1,445 ms (1,430), 32.2 MiB |
| after, 1 thread | 658 ms (650), 19.2 MiB | 2,661 ms (2,650), 36.2 MiB | 855 ms (850), 35.1 MiB | 2,926 ms (2,920), 36.8 MiB | 1,445 ms (1,440), 32.2 MiB |
| ffmpeg, `-threads 1` | 390 ms (420), 52.9 MiB | 2,076 ms (2,170), 97.2 MiB | 580 ms (660), 91.2 MiB | 2,469 ms (2,540), 102.9 MiB | 934 ms (1,000), 98.2 MiB |
| before, default | 102 ms (1,150), 67.8 MiB | 357 ms (4,190), 141.4 MiB | 177 ms (1,510), 135.4 MiB | 493 ms (3,860), 159.0 MiB | 191 ms (2,520), 123.6 MiB |
| after, default | 102 ms (1,150), 67.6 MiB | 353 ms (4,130), 140.8 MiB | 175 ms (1,520), 132.2 MiB | 480 ms (3,730), 158.5 MiB | 190 ms (2,520), 106.2 MiB |
| ffmpeg, default | 83 ms (800), 175.7 MiB | 292 ms (3,170), 294.8 MiB | 147 ms (1,280), 242.9 MiB | 360 ms (3,110), 234.5 MiB | 147 ms (1,620), 238.0 MiB |

The MBAFF stream runs 4.9 % fewer instructions, the field stream 3.7 %, the others 1.1 to
2.1 %. By wall time the MBAFF stream takes 4.5 % less on one thread and 3.6 % less at
default threads on the 4-core machine, and 2.8 % and 2.6 % less on the 16-thread one; the 1080p
High stream 2.6 % and 2.5 % less, and 2.0 % and 1.1 % less; the clean stream about 1 % less on
both. The two CAVLC streams take 0.2 to 1.7 % less on the 4-core machine and the same as before
on the 16-thread one, within 0.5 %. Copies of one binary, the same file byte for byte, spread
by several per cent in wall time on the 4-core machine (eight fresh copies of `main`'s ran the
1080p High stream on one thread in 8,002 to 8,924 ms), so differences of a per cent or two here
say little by themselves; the instruction counts are exact. Frames are identical before and
after on both machines, at one thread and at default threads.

## What is left

At default threads Pieria takes 1.19 to 1.33 times ffmpeg's wall time on the 16-thread machine
and 1.30 to 1.44 times on the 4-core one, with less peak memory (68 to 159 MiB against 176 to
295, and 34 to 75 against 99 to 163): the speed rule (`docs/decisions/speed-and-memory.md`) is
not met.

What these steps leave: in an MBAFF frame the first block left of a macroblock, the first
above it, and the two at its upper corners are still each found by table 6-4's cases, and a
search that reaches a block outside the macroblock from a location still begins with a
division by the picture's width. A CAVLC block's codes have no line that stands out; working
out a block's `nC` is 2.4 % of the field stream's instructions.

## Tried and dropped

- **The signs of the trailing ones read as one field**: 0.3 % more instructions on the 720p
  stream and 0.6 % more on the field stream than reading them a bit at a time.
- **A table of every macroblock's column and row**, in place of the divisions by the picture's
  width that many per-macroblock functions begin with: 0.5 to 1.6 % more instructions on four
  streams, a division being one instruction and a table's entry several, and no gain in time
  that stood out of the 4-core machine's spread between copies of one binary.
- **A block of the macroblock itself answered with no search in raster order**: 0.1 to 0.4 %
  more instructions than the search, which is a few comparisons there. It is kept for MBAFF
  frames, where the search is a call.
- **CABAC's levels decoded first and put after**, as CAVLC's are: 2.4 % more instructions on
  the 1080p High stream and 2.6 % more on the MBAFF one. The levels kept between the two loops
  cost more than the reloads they save.
- **CABAC's count of bits held kept as a mark in the offset** (a bit set below the last bit
  read ahead, so that renormalising counts nothing): 1.6 % more instructions on the 1080p High
  stream. The zero bin loses a subtraction and a comparison for one test, and the compiler
  spends three register moves more around it.
