# AV1 encoder: tiles written in two steps, 2026-12-19

With four tiles a frame was written by four threads at most, one to a tile, and waited for
its largest tile. On several threads a tile is now written in two steps
(`docs/decisions/av1-encoder.md`): every thread finds the symbols of superblock rows, and
the tile's arithmetic coder takes its rows in order as they are ready. The tiles, and so
the streams, are what they were. In short: with the faster coder that came before it, six
1080p encodes at preset 5 take 1.8 to 5.6 % less wall time on four threads on x86-64
(4.4 % of their sum, of which the coder alone gave 0.9 %), and at 20 Mbit/s on 16 threads
on aarch64 they take 9 to 16 % less. Memory is level on x86-64 and within 6 MiB on aarch64.

## What was measured first

Clips A, B and C of the speed comparison (`2026-12-18-av1-speed-rule.md`), 20 frames of
1920 x 1080 (C at 10 bits), preset 5, four tiles, the deblocking filter and CDEF, at a
fixed quantizer (90 for A, 60 for B and C, which give 17, 12 and 24 Mbit/s), on four
threads on x86-64, built against glibc. Milliseconds over the 20 frames:

| Clip | Encode | Writing the tiles, wall | The four tiles' writing, summed | Of that with the coder turned off | The largest tile of each frame |
|---|---|---|---|---|---|
| A | 1,604 | 256 | 448 | 245 | 251 |
| B | 758 | 90 | 243 | 121 | 85 |
| C | 1,165 | 185 | 462 | 224 | 181 |

Writing was 12 to 16 % of the wall time, and the frame waited for its largest tile. About
half of a tile's writing was finding its symbols and their contexts and half the coder,
of which the CDF update was a tenth of the whole (turning only the update off left 405 of
clip A's 448). Turning the coder off is a rough split: the two halves share a cache. Clip
A holds 11.3 million symbols in those 20 frames, 60 % of them in one tile.

So two steps could not halve the writing, and how much they gain hangs on the coder: the
largest tile's symbols are one chain whatever finds them. That is why the coder was made
faster first: a symbol took 8.9 ns in the coder's loop on aarch64 and takes 5.0 (one tile's
6.75 million listed symbols coded in a loop).

## Where the writing's time goes now

The same encodes after the change, milliseconds over the 20 frames, the threads' time
summed except in the first column:

| Clip | Writing the tiles, wall | Finding symbols | Coding them | Waiting for a step | Of the finding, waiting for the row before |
|---|---|---|---|---|---|
| A | 165 (was 256) | 310 | 189 | 137 | 4 |
| B | 75 (was 90) | 169 | 94 | 15 | 17 |
| C | 133 (was 185) | 292 | 190 | 27 | 14 |

Clip A still waits for one tile: it holds 60 % of the symbols, so about 115 of the 189 ms
of coding are one chain, and three threads wait while it ends. Clip B's four tiles are
alike, and its writing is near the work shared by four.

## Numbers

60 frames of each clip at a target bit rate, eight runs of each encode before and after in
turn: the median wall time with the least in brackets. x86-64, 4 cores, 4 threads, built
against glibc; "coder" is the encoder with the faster coder alone:

| Clip | Asked, Mbit/s | Before: wall, s | Coder | Two steps | Saved | Processor s before, after | Peak MiB before, after |
|---|---|---|---|---|---|---|---|
| A | 10 | 4.06 (4.01) | 4.01 (4.01) | 3.84 (3.81) | 5.3 % | 12.8, 12.9 | 252, 252 |
| A | 20 | 5.41 (5.37) | 5.37 (5.36) | 5.11 (5.08) | 5.6 % | 16.8, 16.9 | 253, 252 |
| B | 10 | 2.01 (2.00) | 2.00 (1.99) | 1.97 (1.96) | 2.2 % | 6.1, 6.1 | 246, 246 |
| B | 20 | 3.25 (3.24) | 3.23 (3.21) | 3.20 (3.18) | 1.8 % | 9.5, 9.5 | 246, 246 |
| C | 10 | 2.11 (2.10) | 2.09 (2.09) | 2.01 (2.01) | 4.5 % | 6.2, 6.2 | 415, 415 |
| C | 20 | 2.92 (2.90) | 2.88 (2.87) | 2.77 (2.75) | 5.1 % | 8.6, 8.6 | 425, 425 |

Every three encodes wrote the same stream.

aarch64, 16 cores (12 fast, 4 efficient), 16 threads, 20 frames of each clip at 20 Mbit/s,
eight runs in turn, median wall and peak: clip A 0.370 to 0.310 s (145 to 151 MiB), B 0.275
to 0.250 (133 to 134), C 0.265 to 0.230 (194 to 193). The twelve encodes of the speed
comparison, 60 frames, once each: their wall times sum to 5.64 s against 6.19 s, with 4 to
9 % more processor time (clip A at 20 Mbit/s 7.35 s against 6.88), as sixteen threads start
where four did.

On one thread nothing changes but the coder: each tile is written straight through, which
retires 1.0 to 1.8 % fewer instructions than two steps would there (clip A 30.90 against
31.21 thousand million).

## Against SVT-AV1

The comparison of the speed rule after this change (`bench/av1_speed.py --presets 5 --tools
deblock,cdef --tiles u:1:1`, SVT-AV1 preset 10 through ffmpeg, each at its default
threads). On x86-64 the twelve encodes take 29.65 s against SVT-AV1's 33.39: nine take less
wall time, 0.59 to 0.91 times, and clip A at 10 and 20 Mbit/s and clip B at 20 Mbit/s take
1.25, 1.35 and 1.32 times; peak memory is 235 to 739 MiB against 866 to 1,185. On aarch64
they take 5.64 s against 3.77, each 1.06 to 2.00 times, with 243 to 436 MiB against 849 to
1,156.

## How it was checked

Each clip coded on 1, 2, 3, 4 and 16 threads at 10 Mbit/s on x86-64 wrote one stream, the
stream the encoder before wrote, and its reconstruction was byte for byte the frames dav1d
1.5.5 decoded from it. ffmpeg n9.1 made the clips and ran SVT-AV1 on x86-64.

In the tests, a list of random symbols coded later gives the bytes and the CDFs of coding
them at once; random tiles of blocks searched without their mode, with and without loop
restoration, code to the same bytes written row by row as written through; frames of six
superblocks by four code to the same stream on 1, 2 and 5 threads; and the tests that held
streams to one checksum on one thread and on several now hold the two ways of writing to
it as well.
