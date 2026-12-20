# DTS Express through an FFT, 2026-12-19

`2026-12-19-dts-lbr-speed.md` left DTS Express (LBR) faster than ffmpeg on short files only:
per frame Pieria took 80 µs on aarch64 and 257 µs on x86-64 where ffmpeg took 38 and 119, most
of it in the tonal part's DCT-IV, 64 transforms of 128 lines a frame written as their
definition. Decided 2026-12-19: the transform may round differently, as long as the frames
taken as complete stay those within one step of 16-bit PCM of ffmpeg's decode
(`docs/decisions/dts-lbr.md`). So:

- **The DCT-IV through a 64-point complex FFT** (`lbr/synthesis/dct.rs`): lines 2n and
  127 − 2n make one complex value, turned before and after the FFT. The FFT runs four spectra
  side by side, one in each lane of a vector of four, two joins of radix 2 to a pass over the
  values, the first pass with the input's turn and the last with the output's. 90 ns a
  transform on aarch64, from 607 ns for the sums; its lines are within 4.8e-7 of the spectrum's
  root sum of squares from the exact transform, where the sums came within 1.05e-6.
- **Noise eight draws at a time.** The residual part's generator, `state · a + c` modulo 2^32,
  moves on by any number of draws in one step with that many draws' `a` and `c`, so the 3,840
  draws a frame discards are one step and the others run in eight lanes. Exact: the same
  integers.
- **Smaller exact changes**: the tonal spectra in a ring instead of moving 64 of them each frame;
  the frame's peak in eight lanes; the LPC drift recursions in two lanes where a frame has one
  or two code sets; the transform's work arrays kept between calls.

These change no rounding but the transform's: the output is the FFT version's, bit for bit, at
every step, on both machines.

## Method

As in `2026-12-19-dts-lbr-speed.md`: the `pieria-dts` example `decode` against
`ffmpeg -f dts -i FILE -f f32le -`, both writing to `/dev/null`, taking turns, the first run of
each dropped; the median wall time, with the median processor time in brackets, and the largest
peak memory. "Before" is the code of `2026-12-19-dts-lbr-speed.md`. The x86-64 binaries are glibc
builds.

The files: the real 12.9 s track (151 frames; not in the repository), the 15 committed
`lbr-*.dtshd` streams joined (437 frames, 37.3 s), and that join repeated 8 times (3,496
frames, 4 min 58 s) and 32 times (13,984 frames, 19 min 53 s), so that ffmpeg's start-up
doesn't hide what a frame costs. A frame's cost is the difference between the longest file and
the 37 s one over the frames between them.

- **aarch64 desktop**, ffmpeg 9.0.2, 15 to 21 runs. Other programs ran beside it (load averages
  of 12 to 20 on 16 cores), so its figures vary by a few per cent from run to run.
- **Low-power x86-64** (SSE4.2, no AVX), ffmpeg n9.1, 9 to 11 runs, at a load average under 1.0
  when it started.

## Results

| File | Before | This | ffmpeg | Peak: this / ffmpeg |
|---|---|---|---|---|
| aarch64, real track | 16.6 ms (15.5) | 11.0 ms (9.8) | 31.1 ms (34.1) | 3.3 / 14.6 MiB |
| aarch64, joined, 37 s | — | 18.9 ms (17.8) | 38.4 ms (47.2) | 3.3 / 14.5 MiB |
| aarch64, joined 8 times, 5 min | 276.4 ms (274.6) | 142.9 ms (141.6) | 151.4 ms (228.7) | 3.3 / 15.1 MiB |
| aarch64, joined 32 times, 20 min | — | 515.9 ms (514.7) | 533.8 ms (849.3) | 3.3 / 15.6 MiB |
| x86-64, joined, 37 s | 116.6 ms (110) | 55.1 ms (50) | 136.3 ms (140) | 4.8 / 53.5 MiB |
| x86-64, joined 8 times, 5 min | 904.5 ms (890) | 417.3 ms (410) | 499.8 ms (610) | 4.8 / 53.8 MiB |
| x86-64, joined 32 times, 20 min | 3,609.8 ms (3,590) | 1,657.2 ms (1,650) | 1,749.7 ms (2,190) | 4.8 / 54.3 MiB |

A frame now costs about what it costs ffmpeg: 36.7 µs against 36.6 µs on aarch64, 118.3 µs
against 119.1 µs on x86-64, so the 20-minute file takes 3 % less wall time than ffmpeg on
aarch64 and 5 % less on x86-64, with 40 % and 25 % less processor time (ffmpeg's command line
decodes and writes on separate threads), and a fifth of the memory on aarch64 and a tenth on
x86-64. Per frame that is about 2.2 times as fast as before on both machines.

## What is left

In-process profiles of the joined streams, after these changes: on aarch64 the LPC drift
estimate takes about a fifth of the time, the transform with its overlap-add a fifth, the
residual part's 8-point MDCTs a tenth; on x86-64 (220 gdb samples) the MDCTs 13 %, the transform
with its overlap-add a fifth, the drift 7 %. The drift is a recursion of 1,024 dependent steps
for each frame's code sets, which runs in lanes but can't be shortened without changing how the
bound is worked out. Threads (`docs/decisions/threads.md`) would keep the samples.
