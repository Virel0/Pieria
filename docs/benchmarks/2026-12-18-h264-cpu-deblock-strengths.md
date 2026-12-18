# H.264 decoding on the processor: deblocking strengths by macroblock, 2026-12-18

One change to `pieria-h264`'s deblocking filter for pictures that aren't MBAFF frames, giving
the same pictures as `main`:

- **Strengths a macroblock at a time.** The boundary strengths (bS, 8.7.2.1) of a macroblock's
  32 edge quarters come from bit masks: one shift and OR of the macroblock's coded-block bits
  marks every quarter with bS 2, and only the quarters left are compared for motion, read from
  one copy of the macroblock's vectors. Before, each of up to eight edges looked its four
  quarters up in the picture's grids one by one.
- **Thresholds once per macroblock.** α, β and the tC0 row (tables 8-16 and 8-17) of the inner
  edges are worked out once, and serve the left and top edges too where the macroblock across
  has the same QPs. Before, each edge looked them up again.
- **The edge filters inlined** into the loop over a macroblock's edges, so an edge's lines stay
  in registers between the transpose and the filter.

## Method

The five streams of `2026-12-16-h264-cpu-pass3.md`, made the same way locally and not
committed. Pieria ran as `pieria decode IN -o /dev/null` on one thread and at its default;
ffmpeg as `ffmpeg -i IN -f rawvideo -pix_fmt yuv420p -y /dev/null`, with and without
`-threads 1`. Commands in turn, the first round not counted: medians of wall time over five
rounds on the 16-thread machine and three on the 4-core one, both otherwise idle (static musl
build). "Before" is `main` at 9c73a3c.

## Where deblocking's time went before

A sampling profile of `main` on the 16-thread machine, one thread, in milliseconds (taken in
the pass before this one, at the same commit):

| | 1080p High | clean 1080p | 720p Main CAVLC |
|---|---|---|---|
| whole decode | 3,240 | 1,146 | 871 |
| deblocking | 443 | 164 | 190 |
| of which the filters' arithmetic | 114 | 14 | 41 |
| strengths | 89 | 75 | 50 |
| thresholds and lanes of an edge | 65 | 14 | 27 |
| copying lines in and out, transposing | 117 | 35 | 40 |
| the loops over macroblocks and edges | 58 | 26 | 32 |

The arithmetic already used vector instructions; three quarters of the time was around it.

## Results

Wall time in milliseconds, before → after, and ffmpeg's.

x86-64, 16 threads (AVX2 and AVX-512 present; the build uses SSE2):

| | 720p Main CAVLC | 1080p High | clean 1080p | 1080i MBAFF | 1080i fields |
|---|---|---|---|---|---|
| 1 thread | 890 → 848 | 3,234 → 3,178 | 1,155 → 1,128 | 3,525 → 3,523 | 1,890 → 1,810 |
| ffmpeg, 1 thread | 387 | 2,079 | 579 | 2,471 | 922 |
| default | 137 → 133 | 432 → 424 | 224 → 219 | 583 → 586 | 248 → 244 |
| ffmpeg, default | 83 | 297 | 147 | 362 | 148 |
| peak memory, default (MiB) | 69 | 139 | 134 | 144 | 120 |
| ffmpeg's (MiB) | 160 | 280 | 246 | 225 | 220 |

x86-64, 4 cores without hardware threads (SSE4.2 at most):

| | 720p Main CAVLC | 1080p High | clean 1080p | 1080i MBAFF | 1080i fields |
|---|---|---|---|---|---|
| 1 thread | 3,070 → 2,962 | 9,833 → 9,591 | 4,096 → 3,967 | 9,881 → 9,908 | 6,119 → 5,926 |
| ffmpeg, 1 thread | 1,290 | 4,893 | 1,686 | 5,198 | 2,707 |
| default | 916 → 895 | 2,875 → 2,816 | 1,308 → 1,263 | 2,786 → 2,790 | 1,753 → 1,705 |
| ffmpeg, default | 541 | 1,650 | 767 | 1,690 | 950 |
| peak memory, default (MiB) | 34 | 66 | 67 | 71 | 54 |
| ffmpeg's (MiB) | 102 | 160 | 158 | 141 | 130 |

On one thread that is 2 to 5 % less on the 16-thread machine and 2 to 4 % on the 4-core one;
MBAFF frames keep the edge-by-edge path and don't change. On aarch64 (16 cores, under other
load, three rounds) one thread took 863 → 832 ms, 3,542 → 3,530 ms, 1,277 → 1,259 ms,
3,967 → 3,983 ms and 1,962 → 1,905 ms.

Pieria at its default still takes 1.4 to 1.8 times ffmpeg's wall time on x86-64, with less
than two thirds of its peak memory: **the speed rule isn't met.**

## After the change, and what was tried

Switching parts off on the 4-core machine after the change, one thread, milliseconds of
9,551 / 3,949 / 2,940 (1080p High / clean 1080p / 720p): all deblocking 1,322 / 510 / 555;
strengths and the macroblock loop 317 / 296 / 158; chroma edges 354 / 71 / 114; luma edges
456 / 95 / 184, of which vertical ones 274 / 65 / 108. Chroma costs nearly as much as luma
with half the edges, and vertical edges more than horizontal ones: copying lines into arrays
and transposing them is what is left to remove.

Two further steps were measured on the 4-core machine and dropped:

- reading an edge's lines through one checked window of the plane cut into lines, rather than
  a checked read per line: slower, back at `main`'s time;
- settling a macroblock's left and top edges at once where the neighbour's last column or row
  holds the same motion: no change.
