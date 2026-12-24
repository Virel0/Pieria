# HEVC decoding on the processor, one thread, 2026-12-23

`pieria-hevc` before and after its second stage, which changes how it works and adds no vector
code and no threads (`docs/decisions/hevc-cpu-decoder.md`), against ffmpeg's HEVC decoder on
one thread. It says how far vector code still has to go.

## Method

Four streams made by x265 through ffmpeg at 1920 × 1080, `-preset medium`:

- **Flat, 8 bits:** `testsrc2`, 120 frames, 2.8 MB.
- **Noisy, 8 bits:** `mandelbrot` with noise added, 120 frames, 3.1 MB.
- **Intra, 8 bits:** the same source with every picture intra, 40 frames, 2.9 MB.
- **10 bits:** `mandelbrot`, 120 frames, 2.3 MB.

Pieria ran as a small program that pushes each NAL unit to `pieria_hevc::Decoder` and drops the
frames it hands on (a release build with link-time optimization), built from the first stage and
from this one. ffmpeg ran as `ffmpeg -threads 1 -i IN -f null -`, its own vector code on. The
three took turns, five runs each. The tables give the median wall time and the largest peak
memory; processor time was within 1 % of wall time.

- **x86-64:** a low-power processor of four cores with SSE4.2 and no AVX, ffmpeg 9.1, glibc
  builds, load average about 1.
- **aarch64:** desktop-class, ffmpeg 9.0.2. These times are provisional: other work kept the
  load average near 4.

## Results

x86-64, seconds and peak MB:

| | First stage | This one | ffmpeg |
|---|---|---|---|
| Flat, 8 bits | 5.38, 62 MB | 2.08, 29 MB | 1.31, 85 MB |
| Noisy, 8 bits | 10.67, 63 MB | 2.99, 29 MB | 1.68, 85 MB |
| Intra, 8 bits | 4.30, 38 MB | 1.70, 17 MB | 0.90, 63 MB |
| 10 bits | 9.13, 66 MB | 4.18, 49 MB | 1.92, 106 MB |

aarch64, seconds and peak MB:

| | First stage | This one | ffmpeg |
|---|---|---|---|
| Flat, 8 bits | 1.73, 72 MB | 0.61, 29 MB | 0.48, 56 MB |
| Noisy, 8 bits | 2.84, 69 MB | 0.80, 29 MB | 0.61, 50 MB |
| Intra, 8 bits | 1.45, 41 MB | 0.55, 16 MB | 0.42, 28 MB |
| 10 bits | 2.39, 73 MB | 0.80, 49 MB | 1.68, 71 MB |

## What this says

The stage is 2.2 to 3.6 times faster than the first and takes 39 to 74 % of its memory, less
than ffmpeg in every case. It is still slower than ffmpeg on one thread: by 1.6 to 2.2 times
on x86-64, and by 1.3 times on aarch64 at 8 bits. At 10 bits on aarch64 it is 2.1 times
faster. The speed rule (`docs/decisions/speed-and-memory.md`) isn't met yet.
