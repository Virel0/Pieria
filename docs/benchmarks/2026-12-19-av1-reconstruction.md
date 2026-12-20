# AV1 encoder: the reconstruction only when asked, 2026-12-19

An encoder copied every frame's reconstruction into the planes `Encoded` gives, a frame of
new memory for each frame coded, on one thread. An app that wants the stream never reads
it. The copy is now made only for an encoder asked for it (`with_reconstruction`,
`docs/decisions/av1-encoder.md`); the stream is the same either way. In short: six 1080p
encodes at preset 5 take 1.4 to 4.2 % less wall time on four threads on x86-64 (2.6 % of
their sum) and 6 to 12 MiB less memory.

## Numbers

Clips A, B and C of the speed comparison (`2026-12-18-av1-speed-rule.md`), 60 frames of
1920 x 1080 at 30 a second (C at 10 bits), preset 5, four tiles, the deblocking filter and
CDEF, at a target bit rate, with the reconstruction not written. Eight runs of each encode
before and after, in turn; the median wall time with the least in brackets, the median
processor time and the median peak memory.

x86-64, 4 cores, 4 threads, built against glibc:

| Clip | Asked, Mbit/s | Before: wall, s | After | Saved | Processor s before, after | Peak MiB before, after |
|---|---|---|---|---|---|---|
| A | 10 | 4.04 (4.01) | 3.99 (3.97) | 1.4 % | 12.8, 12.7 | 252, 240 |
| A | 20 | 5.43 (5.39) | 5.33 (5.30) | 1.8 % | 16.8, 16.7 | 253, 241 |
| B | 10 | 2.01 (2.01) | 1.93 (1.91) | 4.2 % | 6.1, 6.0 | 246, 234 |
| B | 20 | 3.25 (3.24) | 3.16 (3.15) | 3.1 % | 9.5, 9.4 | 247, 235 |
| C | 10 | 2.10 (2.10) | 2.02 (2.00) | 4.0 % | 6.1, 6.1 | 415, 409 |
| C | 20 | 2.91 (2.90) | 2.82 (2.81) | 3.1 % | 8.6, 8.5 | 425, 413 |

Every pair of encodes wrote the same stream. The saving is larger than the copy's share of
the processor time because the copy ran on one thread while the others waited.

aarch64, 16 cores, 16 threads, 20 frames of each clip at 20 Mbit/s, eight runs in turn: the
peak fell from 151 to 141 MiB on clip A, from 136 to 129 on B and from 196 to 187 on C.
The machine was busy with other work, so its wall times (medians of 0.70 and 0.71 s on A,
0.47 and 0.43 on B, 0.40 and 0.37 on C) say no more than that nothing got slower.

## Against SVT-AV1

The comparison of the speed rule on x86-64 after this change (`bench/av1_speed.py --presets
5 --tools deblock,cdef --tiles u:1:1 --threads 4`, SVT-AV1 preset 10 through ffmpeg, each
at its default threads): nine of the twelve encodes take less wall time than SVT-AV1's, by
0.57 to 0.90 times; clip A at 10 and 20 Mbit/s and clip B at 20 Mbit/s take 1.29, 1.39 and
1.31 times. Peak memory is 230 to 739 MiB against 857 to 1,179.

## How it was checked

Each clip coded on 1, 2, 3, 4 and 16 threads at 10 Mbit/s wrote one stream, the stream the
encoder before wrote, and with the reconstruction asked for it was byte for byte the frames
dav1d 1.5.5 decoded from that stream. ffmpeg n9.1 made the clips and ran SVT-AV1.
