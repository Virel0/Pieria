# H.264 decoding on the processor: vertical deblocking edges in place, 2026-12-18

One change to `pieria-h264`'s deblocking filter, giving the same pictures as before: a vertical
edge's lines, which are rows of the plane, go from the plane into vector registers, are turned
into lanes, filtered, turned back and stored, in one function compiled for the instructions.
Before, they were copied into an array row by row, each row checked against the plane's length,
turned into lanes in a second array, filtered there, turned back into a third and copied out.
Horizontal edges are as they were.

## Method

As `2026-12-18-h264-cpu-deblock-strengths.md`: the same five streams, the same commands, the
same two x86-64 machines, both otherwise idle, static musl builds, medians of wall time over
five rounds with the first round not counted. "Before" is that note's change (797dd33).

## Results

Wall time in milliseconds, before → after, ffmpeg in brackets.

| | 720p Main CAVLC | 1080p High | clean 1080p | 1080i MBAFF | 1080i fields |
|---|---|---|---|---|---|
| 16 threads, 1 thread | 844 → 821 (387) | 3,163 → 3,108 (2,077) | 1,131 → 1,113 (579) | 3,520 → 3,453 (2,466) | 1,808 → 1,783 (919) |
| same, default | 133 → 129 (83) | 422 → 412 (294) | 221 → 217 (147) | 579 → 575 (361) | 241 → 238 (146) |
| 4 cores, 1 thread | 2,966 → 2,884 (1,287) | 9,586 → 9,720 (4,894) | 3,957 → 3,983 (1,687) | 9,906 → 9,744 (5,198) | 5,918 → 5,791 (2,703) |
| same, default | 892 → 872 (539) | 2,828 → 2,851 (1,650) | 1,270 → 1,276 (776) | 2,779 → 2,738 (1,688) | 1,706 → 1,669 (948) |

On the 16-thread machine one thread takes 1.4 to 2.7 % less time on every stream. At default
threads Pieria takes 1.40 to 1.63 times ffmpeg's wall time there, and 1.62 to 1.76 times on
the 4-core machine: the speed rule is not met.

Peak memory at default threads, MiB, Pieria against ffmpeg: 69, 136, 137, 145 and 106 against
156, 274, 251, 238 and 232 on the 16-thread machine; 36, 66, 67, 71 and 56 against 103, 160,
156, 144 and 128 on the 4-core one.

## The 4-core machine's timings depend on the copy of the file

The 4-core row shows two streams slower. An earlier run on that machine, of a file with the
same bytes copied there under another name, gave on one thread 2,969 → 2,877, 9,585 → 9,374
and 3,962 → 3,924 for the first three streams, and the same again an hour later (2,879,
9,375, 3,920). So one binary timed 9,374 from one copy and 9,720 from another, 3.7 % apart,
each within 0.3 % of itself from round to round. Where the file's pages lie in memory moves
a timing on that machine by more than this change gains, and a single copy can't tell a step
of this size there. The 16-thread machine's rounds show no such spread.

## Tried and dropped

Horizontal edges read and written through the same checked rows, keeping their filter: 0.4 to
0.8 % slower on the 4-core machine on one thread (9,375 → 9,437, 3,920 → 3,935, 2,879 →
2,903), both binaries copied once. Left as it was.
