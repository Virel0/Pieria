# HEVC decoding on the processor, a first timing, 2026-12-23

`pieria-hevc`'s first stage against ffmpeg's HEVC decoder, to know the distance before the
stages that are meant to close it (`docs/decisions/hevc-cpu-decoder.md`). This stage has no
threads and no vector code, so it is compared with ffmpeg on one thread. The numbers are
provisional: the machine was busy with other work while they were taken.

## Method

Two streams made by x265 through ffmpeg, 120 frames each at 1920 × 1080, `-preset medium`
with four B-frames:

- 8 bits, from `testsrc2`, 2.8 MB.
- 10 bits, from `mandelbrot`, 2.3 MB.

Pieria ran as a small program that pushes each NAL unit to `pieria_hevc::Decoder` and drops the
frames it hands on (a release build with link-time optimization; the crate isn't reached from
the `pieria` command yet). ffmpeg 9.0.2 ran as `ffmpeg -threads 1 -i IN -f null -`, and again
with `-cpuflags 0`, its C code alone. Each ran three times; the table gives the lowest processor
time, which other work on the machine disturbs less than wall time. Pieria's frames for the
first stream were checked equal to ffmpeg's byte for byte.

- Desktop-class aarch64, ffmpeg 9.0.2. Other work kept the load average above 20 during the
  runs.
- Not measured on x86-64, and peak memory not measured.

## Results

Processor seconds for 120 frames, one thread:

| | 1080p, 8 bits | 1080p, 10 bits |
|---|---|---|
| Pieria | 2.29 | 3.27 |
| ffmpeg | 0.66 | 2.36 |
| ffmpeg, C code alone | 1.21 | 2.50 |

Pieria takes 3.5 times ffmpeg's time on the first stream and 1.4 times on the second; against
ffmpeg's C code, 1.9 and 1.3 times.

## What this says

The stage decodes correctly and is not yet fast enough to take a job over
(`docs/decisions/speed-and-memory.md`). Nothing was profiled; the known costs are the ones the
stage chose for simplicity: 16-bit samples at 8 bits, an inverse transform that multiplies by
the whole matrix, interpolation through a copied block, loop filters run sample by sample over
the whole picture after it is decoded, and a copy of each picture for the offset filter.
