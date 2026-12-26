# H.265 films on the processor, 2026-12-26

On films `pieria-hevc` took 1.1 to 1.6 times ffmpeg's processor time on one thread of a small
x86-64 machine, and most at 8 bits. No part of the decoder stood out, so thirty small changes were
made and measured one at a time. They take 25 to 37 % off its cycles on one thread and 20 to 34 %
at the default. At the default threads it is now level with ffmpeg or under it on all five of one
film's streams, and 9 % over on the other film, at 640x360.

## Method

- **Streams.** From Sintel (Blender Foundation, CC BY 3.0): 300 pictures at 2048x872 through
  libx265 at 8 bits (preset medium, `-crf 22`) and at 10 (slow, 21); and as a GPU's encoder
  writes it, 300 pictures at 1080p at 8 and at 10 bits and 72 at 3840x2160 at 10. From Big Buck
  Bunny (Blender Foundation, CC BY 3.0): the whole film at 640x360 and 8 bits through libx265,
  14,315 pictures at 0.2 Mbit/s.
- **Machine.** x86-64, 4 cores without hardware threads, SSE4.2 at most, 1.5 MiB of second-level
  cache and 4 MiB of last-level; ffmpeg n9.1. Pieria was built for glibc in the
  `rust:1.99-slim-trixie` container.
- **Figures** are the kernel's counters over whole runs, start to end. Where functions fall in memory
  moves the times by a percent or two, so each step was built with functions aligned to 16, 32, 64
  and 128 bytes, and the mean of the four compared; the tables below take the mean of 32 and
  64. Two runs of the same program differed by up to 0.5 %, so a step's smaller gains
  rest on its instruction count.
- ffmpeg ran as `ffmpeg -i IN -f null -`, which writes no picture. Pieria handed every picture
  on as NV12 or P010, as a job does.

## Before and after

Billions of cycles, one thread:

| | before | after | ffmpeg | after, to ffmpeg |
|---|---|---|---|---|
| 2048x872, 8 bits, libx265 | 17.66 | 12.60 | 12.26 | 1.03 |
| 2048x872, 10 bits, libx265 | 20.36 | 15.37 | 16.46 | 0.93 |
| 1080p, 8 bits, a GPU's | 21.39 | 13.55 | 13.95 | 0.97 |
| 1080p, 10 bits, a GPU's | 21.42 | 14.41 | 16.53 | 0.87 |
| 2160p, 10 bits, a GPU's | 13.32 | 9.33 | 11.96 | 0.78 |
| 640x360, 8 bits, libx265 | 48.45 | 34.27 | 30.47 | 1.12 |

The default threads, five for Pieria:

| | before | after | ffmpeg | after, to ffmpeg |
|---|---|---|---|---|
| 2048x872, 8 bits, libx265 | 19.03 | 14.26 | 14.31 | 1.00 |
| 2048x872, 10 bits, libx265 | 23.52 | 18.88 | 19.77 | 0.96 |
| 1080p, 8 bits, a GPU's | 22.61 | 14.98 | 15.69 | 0.95 |
| 1080p, 10 bits, a GPU's | 24.46 | 17.54 | 19.08 | 0.92 |
| 2160p, 10 bits, a GPU's | 18.76 | 14.99 | 15.32 | 0.98 |
| 640x360, 8 bits, libx265 | 51.95 | 38.32 | 35.08 | 1.09 |

The command line over a minute of each film, default threads, as `bench/hevc_decode.py` runs it
(`pieria gpu-decode --api cpu`): wall time, processor time in brackets and peak memory, medians
of three runs.

| | before | after | ffmpeg | processor time to ffmpeg's |
|---|---|---|---|---|
| 2048x872, 8 bits, libx265 | 8.35 s (29.47), 52 MiB | 6.46 s (23.01), 52 MiB | 6.90 s (22.68), 111 MiB | 1.01 |
| 1080p, 8 bits, a GPU's | 8.94 s (32.18), 43 MiB | 5.91 s (21.05), 43 MiB | 8.22 s (24.13), 97 MiB | 0.87 |
| 1080p, 10 bits, a GPU's | 9.73 s (35.30), 70 MiB | 7.12 s (25.77), 70 MiB | 9.76 s (29.05), 125 MiB | 0.89 |
| 2160p, 10 bits, a GPU's, 30 s | 15.80 s (60.46), 237 MiB | 12.78 s (48.57), 237 MiB | 13.29 s (49.53), 318 MiB | 0.98 |
| 640x360, 8 bits, libx265 | 0.66 s (2.13), 18 MiB | 0.56 s (1.70), 18 MiB | 0.52 s (1.42), 59 MiB | 1.20 |
| synthetic, 8 bits, 5 s | 1.60 s (5.68), 55 MiB | 1.27 s (4.36), 55 MiB | 1.26 s (3.83), 120 MiB | 1.14 |
| synthetic, 10 bits, 5 s | 1.73 s (6.48), 101 MiB | 1.38 s (5.12), 101 MiB | 1.50 s (4.81), 158 MiB | 1.07 |

This path copies each picture once more, which the counters above don't have in them. Peak memory
is what it was, and 0.3 to 0.75 of ffmpeg's.

Four synthetic streams at 1080p (`testsrc2` with noise), one thread, billions of cycles, before,
after and ffmpeg: 4.85, 3.58 and 3.69; 6.20, 4.99 and 4.76 with more noise; 3.64, 2.76 and 2.55 in
intra pictures alone; 6.25, 5.27 and 5.42 at 10 bits. No stream timed is slower than it was.

## Where the time went

240 pictures of Sintel were coded again by libx265 with a fixed QP and its tools switched off one
at a time, and each stream decoded on one thread. Billions of cycles:

| | 8 bits: before | after | ffmpeg | 10 bits: before | after | ffmpeg |
|---|---|---|---|---|---|---|
| P, QP 48: mostly skipped | 2.82 | 2.46 | 3.16 | 3.86 | 3.64 | 4.75 |
| P, QP 28 | 7.07 | 5.65 | 5.77 | 8.18 | 6.98 | 7.72 |
| B, QP 48: mostly skipped | 3.48 | 2.93 | 3.54 | 4.59 | 4.28 | 5.41 |
| B, QP 28 | 7.45 | 5.99 | 6.05 | 8.66 | 7.50 | 8.25 |
| the same, 4 references and all partitions | 7.63 | 6.17 | 6.17 | 8.99 | 7.81 | 8.50 |
| B with deblocking | 8.72 | 7.00 | 7.00 | 9.90 | 8.41 | 9.24 |
| and sample adaptive offset | 9.74 | 7.12 | 7.37 | 10.69 | 8.70 | 9.78 |
| intra only, QP 28 | 16.46 | 12.92 | 11.42 | 16.86 | 13.16 | 13.17 |
| with deblocking | 19.81 | 15.50 | 13.33 | 20.03 | 15.79 | 15.44 |
| and sample adaptive offset | 21.99 | 16.17 | 14.14 | 22.18 | 16.34 | 16.66 |

Before, Pieria was behind on everything but skipped blocks, by 1.2 to 1.6 times at 8 bits, with
intra pictures furthest. Now it is level or ahead on every kind of predicted picture, and
on intra pictures level at 10 bits and 13 to 16 % behind at 8. A profile by function agreed: the largest was a CABAC bin at 6 %, and the rest
lay below 3 %. What helped was one of five things:

- **Memory.** A fence after each line written past the caches, where one for a block does (2 to 3 %);
  cache lines written that way in parts; and pictures that begin anywhere, where at a multiple
  of 64 bytes whole blocks are whole cache lines. The last saves 1.5 % at 8 bits and 4 % at 10 at
  the default threads, and nothing on one.
- **Work done twice:** a block's references and weights settled for each plane, a flat residual
  written out and then added, a prediction written to a block and then copied, a merge list
  built past the candidate asked for, samples written before and again after sample adaptive
  offset.
- **Kernels** where the compiler had made none or a poor one: plain predictions, residuals, the 4x4
  transforms, and edge offset on whole blocks of lines.
- **A direct way for a common case:** the mean of two blocks at whole places, 12 % of the
  samples one film predicts, taken straight from the two pictures (0.2 to 3.1 %).
- **Loops whose length was known only at run time:** the 32-point transform spent more on the bounds
  of a loop that mostly ran once than on its sums (1.0 to 1.9 %).

A profile by source line hid the last one, since its time lay in a dozen intrinsics. Sorting the same
samples by compiled function showed it at 6.6 %.

## Tried and dropped

Each was exact, and none gained on the films:

- a coding unit's QP written only where it changed; QP without a division; the scaling factor
  folded into the level; levels that are all 1 put down by a loop of their own;
- weights of 1 taken as no weights;
- two other forms of the deblocking kernel, and its thresholds kept from the edge before. An early
  test for edges it leaves alone wasn't written, as only 7 % of them are;
- where a block's levels end worked out by sub-block: 0.8 to 2 % more instructions;
- a whole cache line copied by a loop of its own: 1 to 3 % fewer instructions, the same cycles, as
  the stores wait for memory;
- **small pictures kept in the caches** instead of written past them. On one thread the 640x360 film
  gained 1.8 %, but at the default threads it lost 3.6 %, and pictures from 854x364 up lost 1.3 to 3 %
  either way.

## What is left

Intra pictures at 8 bits, where no single function stands out, and the 640x360 film. Its pictures are mostly skipped and merged blocks, so what it pays for is each
block's own bookkeeping and not its samples: `prediction_unit` with what is inlined in it has 12 % of
the time, spread over thirty places. About 7 % is copying finished lines out of the two rows a
picture is decoded in, a copy that decoding in the finished picture itself wouldn't make. That
is a change to how rows and threads share a picture, not tried here.

`bench/hevc_decode.py` times films beside synthetic streams from here on.
