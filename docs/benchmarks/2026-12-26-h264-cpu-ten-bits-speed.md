# H.264 of 10 bits on the processor: fewer bytes moved for each picture, 2026-12-26

`pieria-h264` before and after four copies in its output and its worker threads were made
smaller or taken out, beside ffmpeg. 10-bit streams took 1.3 to 1.4 times ffmpeg's wall time on
x86-64 (`2026-12-24-h264-cpu-ten-bits.md`). At low rates they now take as long as ffmpeg or a
little less; at high rates 1.16 to 1.22 times as long, which this doesn't change much.

## Method

Streams made locally by libx264 (High 10, and High at 8 bits; CABAC; preset medium) from
`testsrc2` with noise, not committed: 1080p of 120 frames at 95 Mbit/s and of 240 at 2.7 Mbit/s,
720p of 240 frames at 32 Mbit/s and of 480 at 1 Mbit/s (the rates at 10 bits), and 640x360 of
1,200 frames at a low rate. Pieria ran as `pieria decode IN -o /dev/null`, ffmpeg as `ffmpeg -i
IN -f rawvideo -y /dev/null`.

- x86-64, 4 cores without hardware threads (SSE4.2 at most, 1.5 MiB of second-level cache and 4
  MiB of last-level), ffmpeg 9.1, load below 1 as each session began, glibc build in the
  `rust:1.99-slim-trixie` container. Medians of seven rounds at default threads and three on one,
  a fresh copy of the binary each round, the programs in turn.
- aarch64, 16 cores, ffmpeg 9.0.2, with other work running.

"Before" is this pull request's base, 8bc50ac1.

## Where the time went

One thread's processor time on x86-64, 1080p at 10 bits, from a sampling profile:

| | entropy decoding | transforms | deblocking | prediction | motion vectors | output |
|---|---|---|---|---|---|---|
| high rate | 61 % | 10 % | 8.5 % | 6 % | 2.4 % | 1.1 % |
| low rate | 14 % | 1.7 % | 12.5 % | 37 % | 17 % | 5.6 % |

At low rates the processor was not the limit, memory was: with four workers the same stream took
1.68 times one thread's processor time, against 1.36 times for ffmpeg. A profile of all threads
gave 12 % to forming the output frame, 10.5 % to copying finished rows to the shared picture, 2 %
to moving the workers' windows and 1.5 % to zeroing the buffer of predictions.

## The change

- **A frame is written from the decoded picture** (`Frame::write_planar`) through a buffer of 64
  KiB, where all of it was first copied, into a buffer zeroed for each frame. Frames handed on
  for encoding are still copied, but to a buffer no longer zeroed first.
- **Finished rows go to the shared picture past the caches** on x86-64
  (`docs/decisions/simd.md`, `simd/stream.rs`). An ordinary store reads the memory it is about to
  overwrite.
- **A worker's window lets go of its rows by their size**, from 64 KiB on and two to eight
  at a time: two at 720p and 1080p, where it was eight at every size.
- **The room for a macroblock's predictions is kept**, not zeroed for each macroblock.

Wall time on x86-64 at default threads, by step, from one build with switches (medians of an
earlier session; the output and prediction buffers changed in all but the first column):

| | before | 8 rows | 8 rows, past the caches | 2 rows | 2 rows, past the caches | ffmpeg |
|---|---|---|---|---|---|---|
| 1080p low, 10 bits | 1,453 ms | 1,327 ms | 1,226 ms | 1,261 ms | 1,163 ms | 1,179 ms |
| 1080p high, 10 bits | 2,664 ms | 2,650 ms | 2,629 ms | 2,638 ms | 2,618 ms | 2,249 ms |
| 720p low, 10 bits | 1,257 ms | 1,134 ms | 1,044 ms | 1,073 ms | 990 ms | 1,028 ms |
| 1080p low, 8 bits | 928 ms | 872 ms | 828 ms | 854 ms | 813 ms | 719 ms |

Letting go of one row or of four at a time was no faster than of two at 720p and 1080p; at
640x360 two, three, four and eight took the same time.

## x86-64, default threads

Wall time, with processor time in brackets, and peak memory:

| 10 bits | 1080p high | 1080p low | 720p high | 720p low | 360p low |
|---|---|---|---|---|---|
| before | 2,664 ms (10,244), 110.8 MiB | 1,463 ms (5,521), 106.9 MiB | 2,031 ms (7,855), 55.6 MiB | 1,253 ms (4,718), 54.7 MiB | 908 ms (3,188), 20.8 MiB |
| after | 2,621 ms (10,105), 99.3 MiB | 1,168 ms (4,429), 93.2 MiB | 1,986 ms (7,666), 50.8 MiB | 990 ms (3,785), 49.4 MiB | 697 ms (2,534), 18.4 MiB |
| ffmpeg | 2,264 ms (7,672), 211.7 MiB | 1,180 ms (4,153), 233.4 MiB | 1,625 ms (5,775), 132.4 MiB | 1,016 ms (3,608), 143.1 MiB | 736 ms (2,352), 77.6 MiB |

| 8 bits | 1080p high | 1080p low | 720p high | 720p low | 360p low |
|---|---|---|---|---|---|
| before | 2,206 ms (8,481), 71.4 MiB | 926 ms (3,511), 67.7 MiB | 1,853 ms (7,189), 37.8 MiB | 806 ms (3,066), 35.1 MiB | 617 ms (2,169), 15.9 MiB |
| after | 2,184 ms (8,389), 66.4 MiB | 814 ms (3,082), 62.1 MiB | 1,821 ms (7,043), 35.7 MiB | 722 ms (2,746), 32.6 MiB | 549 ms (1,928), 14.4 MiB |
| ffmpeg | 1,803 ms (6,142), 144.8 MiB | 718 ms (2,405), 156.1 MiB | 1,457 ms (5,165), 102.1 MiB | 646 ms (2,187), 100.6 MiB | 515 ms (1,520), 68.5 MiB |

At 10 bits the low rates take 20 to 23 % less time than before and 0.95 to 0.99 times
ffmpeg's; the high rates 2 % less, and 1.16 and 1.22 times ffmpeg's. At 8 bits the low rates take
10 to 12 % less. Peak memory is 5 to 13 % lower, and 21 to 47 % of ffmpeg's. The speed rule
(`docs/decisions/speed-and-memory.md`) is met for 10-bit streams at low rates, and still isn't at
high ones or at 8 bits. Every core is busy in all of them.

On one thread at 1080p and 10 bits: 9,190 ms from 9,285 at the high rate (ffmpeg 6,793) and 3,094 ms
from 3,324 at the low one (ffmpeg 1,936, with 1.56 cores in use).

## aarch64

Medians of seven rounds at default threads, 10 bits, with other work running: wall time, with
processor time in brackets, and peak memory.

| | 1080p high | 1080p low | 720p high | 720p low |
|---|---|---|---|---|
| before | 693 ms (6,148), 241 MiB | 205 ms (1,819), 225 MiB | 475 ms (4,667), 120 MiB | 185 ms (1,529), 110 MiB |
| after | 629 ms (6,007), 219 MiB | 201 ms (1,885), 202 MiB | 475 ms (4,459), 110 MiB | 185 ms (1,599), 101 MiB |
| ffmpeg | 957 ms (6,818), 269 MiB | 226 ms (1,551), 265 MiB | 625 ms (5,170), 136 MiB | 198 ms (1,319), 133 MiB |

Pieria took less wall time than ffmpeg in all four, with 8.6 to 9.6 cores in use to ffmpeg's 6.6
to 8.3. The change itself is worth little there: over 21 rounds with less else running, the low
rates took 2 % less processor time at 10 bits and 0.4 to 0.7 % less at 8, wall time differing by
less than runs do. There are no stores past the caches on aarch64.

## What the high rate still costs

The processor's counters on x86-64, one thread, 1080p at 10 bits and the high rate:

| | cycles | instructions | branches mispredicted | last-level cache misses |
|---|---|---|---|---|
| Pieria | 25.8 G | 49.0 G | 190 M | 59 M |
| ffmpeg | 20.9 G | 30.4 G | 201 M | 83 M |

Both lose as many cycles to waiting for data (about 8 G) and to mispredicted branches (3.4 and 4.1
G); Pieria retires more instructions and loses 2.1 G cycles to fetching and decoding them,
ffmpeg 0.9 G. Fewer instructions alone didn't help, though: each bin of CABAC waits for the one
before, and the work taken out had been done while it waited.

AVX2 versions of the deep kernels were not written: this machine has no AVX2, so they couldn't be
timed, and at the high rate the kernels they would replace are a small part of the time.

## Tried and dropped

Cycles on one thread, x86-64, 1080p at 10 bits and the high rate. All gave the same pictures.

- **A branch on whether a bin is its context's most probable symbol**, not selects: 7.8 % more wall
  time, and 6.5 % more at 8 bits, though 5 % faster on random bits.
- **The renormalising shift from the range table**: 0.7 % more wall time.
- **Range and offset at the top of 64 bits**, the shift then being the count of leading zeros and
  the end of the bits held a single 1 in place of a counter: 3 % fewer instructions, 0.9 % more
  cycles.
- **A state's four ranges loaded as one word** before the range is known and picked from by a
  shift: on random bits 4 to 6 % less time a bin on aarch64 and 5 % more on x86-64.
- **The significance map as one loop** that picks the next context by arithmetic: on random bits
  11 to 16 % more time a bin on x86-64.
- **A block's levels kept and then scaled in a loop of their own**, with or without a cheaper
  clamp: 1.7 to 2.1 % more cycles at 8 bits, from 5 % more mispredicted branches.
- **Residual blocks of each size with code of their own**, their arrays' lengths fixed: 8 % fewer
  branches, 0.6 % more cycles.
- **Intra prediction reading its neighbours and writing its directional blocks by lines**: 1 % fewer
  instructions and the same cycles, 0.5 % fewer at 8 bits, and 0.6 to 1.6 % less time on aarch64.
