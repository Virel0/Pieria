# AV1 on the processor against ffmpeg on the small x86-64 machine, 2026-12-29

On the small x86-64 machine the decode of the 8-bit stream, most of whose blocks go through CDEF,
went from 1.09 times ffmpeg's wall time to 0.99, and its credits search from 1.01 to 0.92, in a
little over half of ffmpeg's memory. The 10-bit stream, under ffmpeg's time already, went from 0.89
to 0.87. ffmpeg decodes AV1 there with dav1d (`libdav1d`), the decoder it picks by itself. It takes
less processor time than Pieria does and leaves more of the four cores idle.

## Method

The machine, the streams and the commands are those of `2026-12-28-av1-cpu-loops.md`: four cores,
SSE4.2 and no AVX, 720 frames of 1920 samples across at 8 bits and at 10. Both programs at their
default threads, glibc builds, the machine idle when a set began, the builds before and after and
ffmpeg in turns, seven runs each for the decode and five for the credits search.

## The jobs

The least wall time and the median, then the least processor time, then the largest peak memory.

| Stream | Job | Before | After | ffmpeg | Ratio before | Ratio after |
|---|---|---|---|---|---:|---:|
| 8 bits | decode | 3.76, 3.79 s (13.9), 66 MiB | 3.44, 3.45 s (12.8), 66 MiB | 3.47, 3.49 s (10.8), 118 MiB | 1.09 | 0.99 |
| 8 bits | credits search | 3.14, 3.16 s (11.7), 71 MiB | 2.85, 2.87 s (10.7), 69 MiB | 3.10, 3.11 s (9.1), 99 MiB | 1.02 | 0.92 |
| 10 bits | decode | 3.21, 3.22 s (11.6), 103 MiB | 3.12, 3.13 s (11.5), 106 MiB | 3.59, 3.61 s (10.1), 183 MiB | 0.89 | 0.87 |
| 10 bits | credits search | 2.58, 2.59 s (9.3), 106 MiB | 2.51, 2.51 s (9.2), 111 MiB | 2.73, 2.75 s (6.4), 140 MiB | 0.94 | 0.91 |

The ratios are of the medians. The decoded bytes are the same before and after.

## Each step

The decoder alone on one thread, the least of four runs, thousand millions of cycles. Where the
linker puts the functions moves a figure by up to 0.9 % either way, also of a stream a step doesn't
touch, so a step that gives less than that was kept by the samples a profile finds in the functions
it changed. A dash is a step not measured apart.

| Step | 8 bits | 10 bits |
|---|---:|---:|
| Before | 36.41 | 26.76 |
| The transforms' steps called by name | 35.20 | 26.19 |
| CDEF's bytes held less 128, its direction worked out in registers | 34.73 | 26.16 |
| Rows asked for ahead of time | 34.28 | 26.02 |
| Smooth predictions of bytes weighed in 16 bits | 34.11 | – |
| Inter blocks written in rows of a known length | 33.91 | – |
| Both chroma blocks through CDEF in one call | 33.68 | 26.03 |
| A transform's inputs loaded without asking for each | 33.45 | 25.93 |
| CDEF's blocks at the frame's edges as bytes | 33.27 | 25.99 |
| A division and lane inserts spared for each block | 33.58 | 25.94 |
| Rows of eight or fewer filtered across with one load | 33.06 | 25.93 |
| CDEF's taps laid out for each direction once a frame | 32.60 | 25.78 |

- **The transforms' steps** were handed over as function values. The compiler made a function of
  each, without its leave to use the instructions, so every butterfly in them was a call with its
  registers passed in memory.
- **CDEF's bytes:** the difference of two bytes without a sign takes two subtractions and its sign
  two more; with a sign one subtraction gives it, and one instruction puts the sign back. The
  windows CDEF reads hold the samples less 128, so every tap takes the short way. A block's
  direction is found in the window itself, in registers from its rows to the largest cost.
- **Rows asked for ahead of time:** a block predicted from another frame starts at a place no
  processor foretells, and its rows lie a line of the picture apart. The rows of the reference are
  asked for together (`_mm_prefetch`) as its prediction starts, and those of the vertical edges
  64 bytes before the loop filter comes to them.
- **CDEF's blocks at the frame's edges** went through the filter for 16-bit samples, which knows
  absent ones by their value. The filter of bytes takes a mask of the samples that are there instead.
- **A division for each block** gave the scale of its reference, also where that has the frame's own
  size.
- **Rows of eight or fewer** took a load for each tap and sums of which half were thrown away. One
  load holds every sample they need, and a shuffle for each pair of taps sorts them.

## Tried and left out

- **The rows of CDEF's next window asked for ahead of time:** 0.8 % more cycles at 8 bits.
- **Flat residuals, intra predictions and chroma from luma written in rows of a known length** as
  inter blocks are: 0.4 % fewer instructions at 8 bits, and as many samples in the functions changed.
- **More workers:** 4, 5, 6, 7 and 8 took 3.61, 3.51, 3.47, 3.45 and 3.46 s at 8 bits before the
  last three steps, at some 5 MiB each, and gave nothing past 6 at 10 bits. The default stays one more
  than the processors.

## What is left

- **Processor time** is 1.19 times ffmpeg's at 8 bits and 1.14 at 10.
- **aarch64** takes what it did: on one thread 12.77 thousand million cycles from 12.69 at 8 bits and
  9.31 from 9.36 at 10, the least of three runs by turns under other load, and as many instructions.
  The steps with bytes less 128, the rows asked for ahead and the mask at the frame's edges are
  x86-64's alone.
