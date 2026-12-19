# H.264 decoding on the processor: direct prediction once per 8x8 block, intra modes off a line, and the 4x4 transform's addition, 2026-12-18

Six more steps on the processor's H.264 decoding (`docs/decisions/h264-cpu-decoder.md`) in one
pull request, on top of `2026-12-18-h264-cpu-rows-and-codes.md`'s and found the same way, each
giving the same pictures:

- **Direct prediction's motion once per 8x8 block.** Under `direct_8x8_inference_flag` one
  co-located block decides for the four 4x4 blocks of an 8x8 block (8.4.1.2.1), so the four
  have one motion. It was worked out four times, each time finding the co-located picture and
  macroblock again; it is now worked out once and written to the four. A `debug_assert`
  works out the other three and compares, in debug and fuzz builds.
- **The directional intra modes read off a line.** Every sample that modes 3 to 8 of 4x4 and
  8x8 prediction give is a two-tap or three-tap mean of neighbours that follow each other
  around the block, chosen by one sum of x and y (`x + y` going down and left, `2x − y` for
  vertical-right, and so on). The neighbours are laid out in one line, filtered once, and each
  mode's block read off it; before, each sample chose among its clause's cases and filtered
  its own neighbours. The clauses' formulas stay, as what the tests compare with.
- **The 4x4 inverse transform's addition in registers** (`simd`, SSE2 and NEON). The predicted
  samples went to the vector code through an array of 32-bit numbers on the stack, a row at a
  time, and the sums came back a row at a time. They now go in as two 64-bit numbers, the
  residual is narrowed and added two rows to a vector with saturation, and the block comes
  back in one store. The saturation clips as the twin's clip does.
- **A CAVLC block's levels put in a loop of their own**, after their places are known, so that
  what scaling a level needs isn't held through the code lookups; the code tables' entries
  four bytes wide, one load each; and the bit window's shifts without the clamps no caller
  needs.
- **A macroblock's place in the grids worked out once**: the counts of its 24 blocks and its
  16 intra modes each took a division by the picture's width.
- **Less cleared and less repeated per macroblock**: only the coefficient blocks of the
  transform size it used are cleared, and implicit weights, which take a division, are
  worked out once for the three planes.

## Method

As `2026-12-18-h264-cpu-rows-and-codes.md`: the same five streams, commands and machines.
"Before" is that document's "after", the branch this one follows.

## The change

One thread on the 4-core machine, instructions and cycles from one run each:

| | 720p Main CAVLC | 1080p High | clean 1080p | 1080i MBAFF | 1080i fields |
|---|---|---|---|---|---|
| instructions before | 15.84 G | 52.06 G | 21.35 G | 56.32 G | 32.86 G |
| instructions after | 14.51 G | 49.66 G | 19.29 G | 54.65 G | 30.45 G |
| | -8.4 % | -4.6 % | -9.6 % | -3.0 % | -7.3 % |
| cycles before | 7.58 G | 25.68 G | 10.14 G | 27.00 G | 14.93 G |
| cycles after | 7.13 G | 25.22 G | 9.38 G | 26.29 G | 14.18 G |

Each step's part of that, in instructions on one thread, as a share of the count before:

| | 720p Main CAVLC | 1080p High | clean 1080p | 1080i MBAFF | 1080i fields |
|---|---|---|---|---|---|
| Direct prediction once per 8x8 block | -4.7 % | -2.0 % | -8.2 % | -0.1 % | -0.8 % |
| Directional intra modes off a line | -0.2 % | -1.4 % | -0.1 % | -1.5 % | -1.6 % |
| The 4x4 transform's addition | -1.0 % | -0.6 % | -0.3 % | -0.8 % | -1.6 % |
| CAVLC levels' loop, the grids' place, less cleared | -0.8 % | -0.3 % | -0.2 % | -0.5 % | -1.4 % |
| CAVLC table entries of four bytes | -0.3 % | | | | -0.7 % |
| The bit window's shifts without clamps | -0.7 % | | | | -1.1 % |
| Implicit weights once, intra modes' place once | -0.5 % | -0.2 % | -0.6 % | | -0.2 % |

Wall time (processor time in brackets), peak memory:

| 4 cores | 720p Main CAVLC | 1080p High | clean 1080p | 1080i MBAFF | 1080i fields |
|---|---|---|---|---|---|
| before, 1 thread | 2,705 ms (2,682), 17.2 MiB | 9,291 ms (9,233), 34.4 MiB | 3,600 ms (3,565), 33.1 MiB | 9,748 ms (9,695), 34.6 MiB | 5,362 ms (5,327), 29.5 MiB |
| after, 1 thread | 2,488 ms (2,463), 17.3 MiB | 8,950 ms (8,893), 34.1 MiB | 3,314 ms (3,282), 33.1 MiB | 9,367 ms (9,312), 34.2 MiB | 4,995 ms (4,963), 31.4 MiB |
| ffmpeg, `-threads 1` | 1,281 ms (1,510), 76.1 MiB | 4,888 ms (5,300), 95.2 MiB | 1,680 ms (2,210), 90.2 MiB | 5,192 ms (5,465), 96.1 MiB | 2,697 ms (2,950), 96.7 MiB |
| before, default | 830 ms (3,207), 33.1 MiB | 2,740 ms (10,642), 65.0 MiB | 1,173 ms (4,505), 66.4 MiB | 2,737 ms (10,618), 70.1 MiB | 1,568 ms (6,103), 53.3 MiB |
| after, default | 776 ms (2,983), 33.2 MiB | 2,640 ms (10,258), 64.6 MiB | 1,094 ms (4,215), 63.1 MiB | 2,637 ms (10,250), 69.8 MiB | 1,467 ms (5,723), 55.4 MiB |
| ffmpeg, default | 539 ms (1,735), 102.6 MiB | 1,662 ms (5,825), 150.5 MiB | 767 ms (2,585), 155.0 MiB | 1,694 ms (5,755), 146.1 MiB | 950 ms (3,235), 124.0 MiB |

| 16 threads | 720p Main CAVLC | 1080p High | clean 1080p | 1080i MBAFF | 1080i fields |
|---|---|---|---|---|---|
| before, 1 thread | 779 ms (770), 17.1 MiB | 3,041 ms (3,030), 33.8 MiB | 1,020 ms (1,010), 32.9 MiB | 3,395 ms (3,390), 34.1 MiB | 1,640 ms (1,630), 29.3 MiB |
| after, 1 thread | 728 ms (720), 17.3 MiB | 2,936 ms (2,920), 33.9 MiB | 962 ms (950), 33.1 MiB | 3,333 ms (3,330), 34.2 MiB | 1,575 ms (1,570), 29.5 MiB |
| ffmpeg, `-threads 1` | 385 ms (410), 52.9 MiB | 2,076 ms (2,170), 97.3 MiB | 580 ms (660), 91.1 MiB | 2,465 ms (2,540), 102.0 MiB | 921 ms (980), 98.1 MiB |
| before, default | 120 ms (1,400), 66.3 MiB | 402 ms (4,850), 136.0 MiB | 204 ms (1,800), 133.8 MiB | 563 ms (4,470), 144.3 MiB | 218 ms (2,930), 115.2 MiB |
| after, default | 114 ms (1,290), 66.5 MiB | 393 ms (4,640), 136.6 MiB | 194 ms (1,660), 133.9 MiB | 557 ms (4,370), 144.8 MiB | 210 ms (2,800), 110.7 MiB |
| ffmpeg, default | 82 ms (790), 149.4 MiB | 296 ms (3,180), 276.8 MiB | 149 ms (1,290), 243.0 MiB | 362 ms (3,120), 225.5 MiB | 147 ms (1,590), 225.8 MiB |

On the 4-core machine the clean stream and 720p take 8 % less time on one thread and 7 % less at
the default, the field stream 7 % and 6 %, 1080p High and MBAFF 4 % either way. On the 16-thread
machine 720p takes 7 % and 5 % less, the clean stream 6 % and 5 %, the field stream 4 %, 1080p
High 4 % and 2 %, MBAFF 2 % and 1 %.

Every stream's frames were checked equal to the branch before on both machines at 1 and default
threads.

The speed rule still isn't met: at both programs' defaults Pieria takes 1.3 to 1.5 times
ffmpeg's wall time on the 16-thread machine and 1.4 to 1.6 times on the 4-core one. On one
thread it runs 2.2 to 2.4 times ffmpeg's instructions (14.51 G against 5.93 G on 720p, 49.66 G
against 22.58 G on 1080p High), from 2.5 to 3.1 before the two pull requests. Its peak memory
is below ffmpeg's.

## Tried and left out

Each against the step before it, same pictures, one thread on the 4-core machine:

- **CABAC's levels put in a loop of their own**, as CAVLC's now are: 0.3 % more instructions on
  1080p High and MBAFF. The 64 values it keeps between the bins and the loop cost more than
  the reloads they save.
- **The arithmetic decoder's word read kept out of line**, so that the reader's place and data
  stay out of the bins' registers: 1.9 % more instructions on 1080p High and 2.3 % on MBAFF.
- **Intra blocks filled by plain loops** in place of `std::array::from_fn`: 1.0 % more
  instructions on 1080p High and 13 % more cycles. The directional modes here store each
  sample straight into its line of the picture for that reason: no row is put together on the
  stack and copied out whole.
- **The whole-sample copy and the unweighted write of a predicted block as functions of their
  own:** between no change and 0.4 % more instructions.

Two builds whose hot code is the same differed by up to 3 % in cycles on that machine, from
where the code landed: a step was judged by its instructions, and the pull request by its
time.
