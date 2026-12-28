# AV1 decoding on the processor, the motion field and NEON kernels, 2026-12-27

`pieria-av1dec` before and after eight steps, against ffmpeg's AV1 decoding (which is dav1d),
on the two machines of the whole comparison, where decoding AV1 took 1.10 and 1.20 times as
long as ffmpeg (#677). "Before" is the decoder of `2026-12-24-av1-cpu-edges.md`.

What changed:

1. **One vector for each block of the motion field.** The motion field process writes seven
   vectors for a block, the same one scaled by the distance to each reference frame. The
   field keeps that one and scales it when a block asks.
2. **The interpolation filters in NEON**, for bytes and for 16-bit numbers.
3. **A compound at whole samples averaged directly.** Two predictions that are both the
   reference's samples as they are give the mean of those samples, halves rounded up.
4. **CDEF in NEON** for blocks of bytes, the costs of the directions, and the rows of the
   window joined in a register.
5. **The loop filter on NEON lanes.**
6. **The Wiener filter's lines multiplied in pairs** with SSE4.1.

Steps 1, 3 and 6 change what x86-64 runs; steps 2, 4 and 5 are aarch64's alone.

## Method

Two streams of 720 frames, both from the free film Sintel through SVT-AV1 and ffmpeg at 1920
samples across:

- **10 bits:** the AV1 file of the whole comparison, 30 seconds from the second minute, preset
  8, `crf=28`, 0.9 Mbit/s of video. Each machine made its own, so the two aren't the same
  bytes. Most of its blocks are skipped or predicted at whole samples.
- **8 bits:** 30 seconds from 400 seconds in, preset 6, `crf=24`, 1.1 Mbit/s, made once and
  copied. Seven of ten of its 8x8 blocks go through CDEF.

Pieria ran as `pieria gpu-decode IN -o /dev/null --api cpu` at its default thread count, ffmpeg
as `ffmpeg -i IN -map 0:v:0 -f rawvideo /dev/null`, by turns. The tables give the least wall
time, the least processor time and the largest peak memory of the runs. Both decoders give the
same samples for every frame of both streams.

- **x86-64:** low-power, four cores, SSE4.2 and no AVX, a glibc build, load average below 1,
  three runs each.
- **aarch64:** desktop-class, sixteen cores, seven runs of the 10-bit stream and five of the
  other, with other work on the machine at a load average of 4 to 7.

## Results

x86-64, wall time, processor time and peak memory:

| | Before | After | ffmpeg |
|---|---|---|---|
| 10 bits | 3.91 s, 14.37 s, 104 MiB | 3.56 s, 13.03 s, 104 MiB | 3.58 s, 10.00 s, 178 MiB |
| 8 bits | 4.90 s, 17.75 s, 60 MiB | 4.76 s, 17.41 s, 61 MiB | 3.46 s, 10.73 s, 123 MiB |

aarch64:

| | Before | After | ffmpeg |
|---|---|---|---|
| 10 bits | 0.72 s, 4.30 s, 140 MiB | 0.55 s, 3.32 s, 141 MiB | 0.59 s, 2.84 s, 177 MiB |
| 8 bits | 0.99 s, 6.88 s, 91 MiB | 0.63 s, 4.89 s, 85 MiB | 0.51 s, 3.45 s, 109 MiB |

aarch64 on one thread, processor time and instructions: Pieria through a program that pushes
each unit to the decoder and drops the frames, ffmpeg with `-threads 1`, three runs each:

| | Before | After | ffmpeg |
|---|---|---|---|
| 10 bits | 3.45 s, 66.7 G | 2.62 s, 48.9 G | 1.81 s, 22.6 G |
| 8 bits | 6.29 s, 140.6 G | 4.35 s, 95.5 G | 2.43 s, 39.5 G |

## Each step

On aarch64, one thread, the builds before and after a step taking turns. For the 10-bit
stream, the least time of decodes of its first 240 units:

| Step | Before | After | |
|---|---|---|---|
| The motion field | 1.466 s | 1.346 s | 8 % less |
| The filters in NEON | 1.321 s | 1.182 s | 11 % less |
| The mean at whole samples | 1.234 s | 1.199 s | 3 % less |
| CDEF in NEON | 1.111 s | 1.091 s | 2 % less |
| The loop filter's lanes | 1.126 s | 1.113 s | 1 % less |

For the 8-bit stream, the processor's cycles for all of it:

| Step | Before | After | |
|---|---|---|---|
| CDEF in NEON | 23.27 G | 18.27 G | 21 % less |
| The loop filter's lanes | 19.63 G | 18.28 G | 7 % less |

On x86-64 steps 1 and 3 together took the 10-bit stream from 3.88 s to 3.59 s and the 8-bit
one from 4.90 s to 4.80 s, and the Wiener filter's pairs took them on to 3.56 s and 4.76 s.

## Where the time goes now

aarch64, one thread, by samples of the program counter:

| | 10 bits | 8 bits |
|---|---|---|
| CDEF | 15 % | 33 % |
| Inverse transforms and reconstruction | 10 % | 21 % |
| Interpolation filters | 16 % | 11 % |
| Other inter prediction | 15 % | 6 % |
| Reading blocks, vectors, symbols and coefficients | 22 % | 12 % |
| Loop filter | 3 % | 5 % |
| Loop restoration | 6 % | 4 % |
| Motion field | 5 % | 1 % |

The 10-bit column is from before steps 4 and 5, which changed it by 3 %.

x86-64 at the default thread count, by stopping the 8-bit decode in a debugger 108 times: of
211 threads found at work, 46 % were in CDEF, 14 % in the transforms, 9 % in the interpolation
filters, 8 % in other inter prediction and 6 % in the loop filter.

CDEF on aarch64, by leaving parts of it out and counting: the 8-bit stream filters 12.5
million 8x8 blocks, each with its chroma in some 3,100 instructions and 520 cycles. The
direction takes 730 of the instructions, the filters 1,350, copying the window 560 and what
is left, the strengths, the taps and the loop over blocks, 450.

## Tried and left out

- **The Wiener filter in NEON**, with the lines in pairs: 0.5 to 0.8 % more time than what
  the compiler makes of the twin.
- **The byte filter's rows loaded as registers** in place of 64-bit numbers: 4.5 % more
  instructions and 5 % more cycles on the 8-bit stream.
- **The direction's samples gathered a row at a time**: 2.4 % more instructions.

Two things cost the first NEON filters their gain and are worth knowing. A load that copies
a short slice to an array first and reads the array made the compiler emit one call of the
copy for whole registers too; with the copy out of line the same kernel went from 1 % slower
than the twin to 11 % faster. And rotating an array of registers by one compiled to a copy
through memory, where moving each to the place before it stays in registers.

## What this says

On the 10-bit stream both machines now meet the rule: 0.99 of ffmpeg's wall time on x86-64 and
0.93 on aarch64, in 58 % and 80 % of its memory. On x86-64 that is by 0.02 s, within what
the runs differ by.

On the 8-bit stream neither does: 1.38 times ffmpeg's wall time on x86-64, down from 1.42,
and 1.24 on aarch64, down from 1.94. Memory is within ffmpeg's on both. Processor time is
1.6 times ffmpeg's on x86-64 and 1.4 times on aarch64. What separates the two streams is how
many blocks CDEF filters, and CDEF is where the largest part of the time is on both machines.
On aarch64 the inverse transforms still run on plain lanes.
