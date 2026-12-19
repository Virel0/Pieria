# H.264 decoding on the processor: a CABAC bin in fewer instructions, 2026-12-19

Five steps on CABAC decoding in the processor's H.264 decoder
(`docs/decisions/h264-cpu-decoder.md`) in one pull request. CABAC residual blocks were a third
of the 1080p High stream's instructions and nearly half of the MBAFF stream's, most of it the
bins of the significance maps at about 38 instructions each. The steps come from reading that
loop's instructions one by one. Each gives the same pictures:

- **The bin read beside the next state.** The table of a context's two next states now holds,
  in the byte above each, the bin that symbol is. The select that picks the state to keep
  picks the bin with it, so the bin is no longer worked out from the old state and a second
  comparison of the offset with the range.
- **One comparison for the three picks.** The offset less the scaled range is taken once, and
  its borrow picks the offset, the range and the state.
- **The range table by range bits, then state**, beside the next states in one static. Bits 6
  and 7 of `codIRange` moved up by two and the state make the place, with no shift of the
  range down, and one address reaches both tables.
- **An 8x8 block's contexts held on the stack through its significance map.** Its 15
  significance and 9 last-significance states are copied into 32 bytes, used from there with
  places of five bits that need no check, and copied back. Alone this is 0.3 % of the 1080p
  High stream; without it the other steps lose a percent of instructions and 6 to 10 % of
  cycles on the two CABAC streams, so it stays.
- **A block's neighbours inside its macroblock read from the grids.** `coded_block_flag`'s
  context (9.3.3.1.1.9) and CAVLC's `nC` (9.2.1) look at the blocks left of and above a block.
  Where those lie in the same macroblock they were decoded just before and their counts are in
  the grid beside the block's, in MBAFF frames too; only neighbours in another macroblock are
  looked up (6.4.11.4). A `debug_assert` makes the lookup as well and compares, in debug and
  fuzz builds. A macroblock's place in the grids is worked out once and carried with it,
  where each block took a division.

## Method

As `2026-12-19-h264-cpu-deblock-bytes.md`: the same five streams, commands and machines, x86-64
binaries linked against glibc. "Before" is `main` with
`2026-12-18-h264-cpu-deblock-in-place.md`'s change; this pull request and that note's are
apart and add up.

## The change

One thread on the 4-core machine:

| | 720p Main CAVLC | 1080p High | clean 1080p | 1080i MBAFF | 1080i fields |
|---|---|---|---|---|---|
| instructions before | 13.97 G | 48.11 G | 18.94 G | 52.82 G | 29.41 G |
| instructions after | 13.95 G | 45.58 G | 18.41 G | 48.85 G | 29.29 G |
| | -0.1 % | -5.2 % | -2.8 % | -7.5 % | -0.4 % |
| cycles before | 6.92 G | 24.27 G | 9.06 G | 25.47 G | 13.76 G |
| cycles after | 6.79 G | 23.89 G | 9.01 G | 24.59 G | 13.49 G |

Each step's part of that, in instructions on one thread, as a share of the count before (from
static builds of each step, in the order they were made):

| | 720p Main CAVLC | 1080p High | clean 1080p | 1080i MBAFF | 1080i fields |
|---|---|---|---|---|---|
| An 8x8 block's contexts on the stack | | -0.3 % | -0.1 % | | |
| The bin beside the next state | | -1.8 % | -1.0 % | -2.5 % | |
| One comparison for the three picks | | -0.5 % | -0.4 % | -0.7 % | |
| The range table by range bits, then state | | -1.7 % | -0.9 % | -2.4 % | |
| Neighbours inside the macroblock from the grids | -0.1 % | -1.0 % | -0.5 % | -1.8 % | -0.4 % |

Wall time, with processor time in brackets and peak memory, before and after, beside ffmpeg:

| 4 cores | 720p Main CAVLC | 1080p High | clean 1080p | 1080i MBAFF | 1080i fields |
|---|---|---|---|---|---|
| before, 1 thread | 2,413 ms (2,390), 19.7 MiB | 8,728 ms (8,673), 36.5 MiB | 3,186 ms (3,158), 35.4 MiB | 9,032 ms (8,982), 37.2 MiB | 4,799 ms (4,768), 33.4 MiB |
| after, 1 thread | 2,379 ms (2,352), 20.1 MiB | 8,248 ms (8,197), 36.4 MiB | 3,128 ms (3,098), 35.6 MiB | 8,624 ms (8,577), 37.6 MiB | 4,727 ms (4,695), 32.6 MiB |
| ffmpeg, `-threads 1` | 1,284 ms (1,510), 76.0 MiB | 4,890 ms (5,315), 96.2 MiB | 1,681 ms (2,215), 89.7 MiB | 5,196 ms (5,455), 96.5 MiB | 2,706 ms (2,955), 96.1 MiB |
| before, default | 743 ms (2,862), 34.7 MiB | 2,568 ms (9,987), 66.4 MiB | 1,062 ms (4,098), 67.7 MiB | 2,531 ms (9,825), 74.9 MiB | 1,399 ms (5,462), 57.4 MiB |
| after, default | 727 ms (2,810), 34.1 MiB | 2,451 ms (9,543), 66.1 MiB | 1,046 ms (4,037), 68.4 MiB | 2,430 ms (9,425), 75.0 MiB | 1,384 ms (5,403), 55.4 MiB |
| ffmpeg, default | 537 ms (1,735), 100.3 MiB | 1,647 ms (5,800), 155.6 MiB | 773 ms (2,605), 154.4 MiB | 1,676 ms (5,735), 141.1 MiB | 947 ms (3,220), 123.9 MiB |

| 16 threads | 720p Main CAVLC | 1080p High | clean 1080p | 1080i MBAFF | 1080i fields |
|---|---|---|---|---|---|
| before, 1 thread | 695 ms (690), 19.4 MiB | 2,864 ms (2,850), 36.2 MiB | 918 ms (900), 35.2 MiB | 3,165 ms (3,160), 36.7 MiB | 1,510 ms (1,500), 32.2 MiB |
| after, 1 thread | 695 ms (680), 19.2 MiB | 2,802 ms (2,790), 36.2 MiB | 906 ms (890), 35.0 MiB | 3,101 ms (3,090), 36.9 MiB | 1,502 ms (1,490), 32.2 MiB |
| ffmpeg, `-threads 1` | 390 ms (420), 52.7 MiB | 2,082 ms (2,180), 97.2 MiB | 582 ms (660), 91.1 MiB | 2,469 ms (2,540), 100.1 MiB | 931 ms (1,000), 98.1 MiB |
| before, default | 107 ms (1,220), 70.2 MiB | 375 ms (4,420), 141.2 MiB | 185 ms (1,580), 132.4 MiB | 525 ms (4,090), 159.6 MiB | 196 ms (2,630), 118.8 MiB |
| after, default | 106 ms (1,220), 70.5 MiB | 369 ms (4,370), 141.0 MiB | 183 ms (1,580), 132.2 MiB | 510 ms (4,000), 159.3 MiB | 199 ms (2,610), 124.6 MiB |
| ffmpeg, default | 83 ms (780), 175.8 MiB | 294 ms (3,180), 277.0 MiB | 146 ms (1,290), 237.2 MiB | 362 ms (3,120), 232.0 MiB | 151 ms (1,610), 225.8 MiB |

On the two CABAC streams with residual in most macroblocks, 1080p High and MBAFF, one thread
takes 5.5 and 4.5 % less time on the 4-core machine and 2.2 and 2.0 % less on the 16-thread
one; at default threads 4.6 and 4.0 %, and 1.6 and 2.9 %. The CAVLC streams move by a percent
or two either way, as their timings do from run to run (the field stream's 196 to 199 ms on
the 16-thread machine at default threads is within that). Frames are identical before and
after on both machines, at one thread and at default threads.

At default threads Pieria takes 1.25 to 1.41 times ffmpeg's wall time on the 16-thread machine
and 1.35 to 1.49 times on the 4-core one: the speed rule
(`docs/decisions/speed-and-memory.md`) is not met.

## Tried and dropped

- **One row of eight bytes per state** holding its four ranges and two next states: 0.6 % more
  instructions on the 1080p High stream and 1.8 % more on MBAFF, and 4 to 12 % more cycles.
  The row is loaded whole and its fields shifted out, which the next bin of the same context
  waits for.
- **An 8x8 block's last-significance place looked up only for a coefficient**, not for every
  place: 0.3 % fewer instructions on MBAFF and 0.6 % more on 1080p High.
