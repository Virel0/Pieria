# H.264 decoding on the processor: filters that keep their rows, CAVLC codes, intra rows and the search for emulation prevention bytes, 2026-12-18

Four steps on the processor's H.264 decoding (`docs/decisions/h264-cpu-decoder.md`) in one pull
request, each found in a profile of instructions and each giving the same pictures as `main`:

- **Interpolation filters that keep their rows** (`pieria-h264`'s `simd` module, SSE2 and NEON):
  the vertical 6-tap filter loaded and widened six rows for every row it wrote, five of them
  the row above's; it now keeps them. The centre filter keeps the five rows of horizontal sums
  the same way, with no table of all of them on the stack. The chroma filter keeps a row's
  lower corners as the next row's upper ones, and leaves out the lower row's products where
  the vector has no vertical fraction. Every filter takes its rows a stride at a time from
  what is left of the source (`mc::interp::Lines`), one check a row, where each load added its
  place up and checked it.
- **Emulation prevention bytes found by a search** (`pieria_headers::nal::rbsp`): a byte is one
  exactly when it is `03` after two `00`, so the payload is looked at where the `03` could be,
  three bytes on after any byte that is neither `00` nor `03`, and what lies between two of
  them is copied in one piece. Before, every byte went through a count of zeros and a push.
- **CAVLC residual blocks read from bits held ahead** (`bits::Ahead`): a block's codes are read
  from a register holding the next 32 bits or more, loaded again every 25 bits or so, where
  each code loaded the eight bytes at the reader's place. The levels' short codes (a prefix
  below 14) take a path of their own, the long ones a function kept out of line. And `nC` reads
  the count of a neighbour inside the macroblock from the grid beside the block's, without
  looking the neighbour up.
- **Intra-predicted blocks formed mode by mode and written by rows** (`intra`): a 4x4, 8x8 or
  16x16 block is worked out in a loop for its mode into an array and written a line at a time,
  each line one check. Before, every sample chose its mode's formula and was written through
  its own multiplication and check.

No new `unsafe`: the filters' only `unsafe` stays the loads and stores of whole arrays and the
calls after the run-time check, as before.

## Method

The five streams of `2026-12-16-h264-cpu-pass3.md`, made the same way locally and not committed.
Pieria ran as `pieria decode IN -o /dev/null`, ffmpeg as
`ffmpeg -i IN -f rawvideo -pix_fmt yuv420p -y /dev/null`, each on one thread and at its default.
"Before" is `main` at 634b3d6.

- x86-64, 4 cores without hardware threads (SSE4.2 at most), ffmpeg 9.1, otherwise idle, static
  musl build. Instructions and cycles come from the kernel's counters, user mode, read by a
  small launcher around each command (not committed). Times are means over three fresh copies
  of each binary, two rounds each after one not counted, as two copies of one binary differ by
  up to 4 % there.
- x86-64, 16 threads, ffmpeg 9.1, otherwise idle: medians of five rounds after one not counted.
  That machine doesn't let a user read the counters.

## Where the instructions were

A sample every million instructions on the 4-core machine, one thread, in a build with symbols,
by the function not inlined, before these steps:

| | 720p Main CAVLC | 1080p High | clean 1080p | 1080i MBAFF | 1080i fields |
|---|---|---|---|---|---|
| CABAC residual blocks | 2.5 % | 28.8 % | 15.6 % | 41.9 % | 3.8 % |
| CAVLC residual blocks | 13.9 % | | | | 27.4 % |
| Deblocking's edges | 15.7 % | 12.9 % | 6.9 % | 8.5 % | 12.1 % |
| The interpolation filters themselves | 12.6 % | 8.9 % | 3.9 % | 3.2 % | 8.7 % |
| Reconstruction (intra, transforms) | 6.8 % | 7.2 % | 2.6 % | 6.2 % | 9.1 % |
| Emulation prevention bytes | 2.7 % | 2.7 % | 1.8 % | 3.9 % | 5.3 % |

Inside the filters the vertical one led (4.5 % of 720p), then chroma (3.4 %), horizontal (2.8 %)
and centre (1.9 %).

## The change

One thread on the 4-core machine, instructions and cycles from one run each:

| | 720p Main CAVLC | 1080p High | clean 1080p | 1080i MBAFF | 1080i fields |
|---|---|---|---|---|---|
| instructions before | 17.25 G | 55.55 G | 22.02 G | 59.38 G | 37.40 G |
| instructions after | 15.84 G | 52.06 G | 21.35 G | 56.32 G | 32.86 G |
| | -8.2 % | -6.3 % | -3.1 % | -5.1 % | -12.1 % |
| cycles before | 8.07 G | 26.69 G | 10.33 G | 28.09 G | 16.48 G |
| cycles after | 7.58 G | 25.68 G | 10.11 G | 27.00 G | 14.92 G |

Each step alone, in instructions on one thread (the filters against `main`, the others against
`main` before its last H.264 change, 474c2b0, where they were first measured):

| | 720p Main CAVLC | 1080p High | clean 1080p | 1080i MBAFF | 1080i fields |
|---|---|---|---|---|---|
| Interpolation filters | -3.1 % | -2.3 % | -1.0 % | -0.8 % | -2.2 % |
| Emulation prevention bytes | -2.3 % | -2.3 % | -1.4 % | -3.4 % | -4.6 % |
| CAVLC: bits held ahead | -0.4 % | | | | -1.2 % |
| CAVLC: with the levels' short codes | -1.3 % | | | | -2.6 % |
| CAVLC: with `nC` from the grid | -1.8 % | | | | -3.7 % |
| Intra blocks by rows | -0.7 % | -1.7 % | -0.4 % | -1.0 % | -1.5 % |

Wall time (processor time in brackets), peak memory:

| 4 cores | 720p Main CAVLC | 1080p High | clean 1080p | 1080i MBAFF | 1080i fields |
|---|---|---|---|---|---|
| before, 1 thread | 2,846 ms (2,822), 17.2 MiB | 9,440 ms (9,380), 34.2 MiB | 3,656 ms (3,622), 33.7 MiB | 9,965 ms (9,913), 34.1 MiB | 5,843 ms (5,800), 30.4 MiB |
| after, 1 thread | 2,711 ms (2,685), 17.2 MiB | 9,175 ms (9,118), 34.2 MiB | 3,596 ms (3,568), 33.1 MiB | 9,568 ms (9,517), 34.5 MiB | 5,357 ms (5,322), 29.5 MiB |
| ffmpeg, `-threads 1` | 1,283 ms (1,510), 76.1 MiB | 4,884 ms (5,345), 96.0 MiB | 1,680 ms (2,205), 90.0 MiB | 5,191 ms (5,465), 95.8 MiB | 2,701 ms (2,960), 96.3 MiB |
| before, default | 863 ms (3,327), 33.2 MiB | 2,776 ms (10,805), 64.8 MiB | 1,185 ms (4,563), 69.4 MiB | 2,789 ms (10,850), 70.0 MiB | 1,680 ms (6,563), 53.2 MiB |
| after, default | 830 ms (3,207), 33.1 MiB | 2,723 ms (10,577), 64.7 MiB | 1,176 ms (4,517), 66.0 MiB | 2,704 ms (10,477), 70.3 MiB | 1,563 ms (6,092), 52.6 MiB |
| ffmpeg, default | 541 ms (1,730), 100.1 MiB | 1,654 ms (5,810), 157.4 MiB | 771 ms (2,610), 154.4 MiB | 1,685 ms (5,760), 141.8 MiB | 954 ms (3,240), 121.6 MiB |

| 16 threads | 720p Main CAVLC | 1080p High | clean 1080p | 1080i MBAFF | 1080i fields |
|---|---|---|---|---|---|
| before, 1 thread | 974 ms (970), 17.2 MiB | 3,413 ms (3,410), 33.7 MiB | 1,084 ms (1,070), 32.9 MiB | 3,623 ms (3,620), 34.0 MiB | 1,838 ms (1,830), 29.2 MiB |
| after, 1 thread | 961 ms (960), 17.0 MiB | 3,258 ms (3,250), 33.7 MiB | 1,026 ms (1,020), 32.6 MiB | 3,554 ms (3,540), 33.9 MiB | 1,673 ms (1,660), 29.2 MiB |
| ffmpeg, `-threads 1` | 441 ms (490), 52.7 MiB | 2,188 ms (2,310), 97.4 MiB | 587 ms (670), 91.0 MiB | 2,527 ms (2,600), 100.3 MiB | 940 ms (1,000), 98.2 MiB |
| before, default | 155 ms (1,580), 68.0 MiB | 431 ms (5,130), 135.8 MiB | 212 ms (1,850), 136.9 MiB | 585 ms (4,680), 143.6 MiB | 245 ms (3,180), 107.8 MiB |
| after, default | 154 ms (1,480), 65.9 MiB | 427 ms (4,930), 139.7 MiB | 209 ms (1,830), 136.2 MiB | 574 ms (4,560), 144.4 MiB | 222 ms (2,950), 107.6 MiB |
| ffmpeg, default | 101 ms (890), 158.3 MiB | 301 ms (3,210), 280.1 MiB | 152 ms (1,310), 260.4 MiB | 368 ms (3,150), 228.1 MiB | 150 ms (1,620), 231.3 MiB |

On the 4-core machine the field stream takes 8 % less time on one thread and 7 % less at the
default, 720p 5 % and 4 %, MBAFF 4 % and 3 %, 1080p High 3 % and 2 %, the clean stream 2 % and
1 %. On the 16-thread machine the field stream takes 9 % less either way; the others 1 to 5 %
less on one thread and under 2 % less at the default. Every stream's frames were checked equal
to `main`'s on both machines at 1 and default threads.

The speed rule still isn't met: at both programs' defaults Pieria takes 1.4 to 1.6 times
ffmpeg's wall time on the 16-thread machine and 1.5 to 1.7 times on the 4-core one. Its peak
memory is below ffmpeg's.

## Tried and left out

- **The horizontal, centre and chroma filters with SSSE3** (a row's samples paired by a byte
  shuffle, each pair multiplied by its two taps and added in one instruction), chosen at run
  time over SSE2: against the SSE2 filters above, 0.7 % fewer instructions on 720p and 0.3 % on
  1080p High, but 1.3 % and 1.9 % more cycles there and 2.7 % more on the field stream. The
  4-core machine's processor runs those two instructions slowly, and a third set of filters
  would need its own tests beside the twins'. Left out.

## What is left

A sample every million instructions after these steps puts first, on one thread: CABAC residual
blocks (31 % of 1080p High, 44 % of MBAFF), deblocking's edges (14 to 17 % of 720p, 1080p High
and the field stream), CAVLC residual blocks (28 % of the field stream, 14 % of 720p), and on
the clean stream the deblocking strengths (9 %), direct prediction (13 %) and the code around
the filters that predicts a block and writes it (12 %).
