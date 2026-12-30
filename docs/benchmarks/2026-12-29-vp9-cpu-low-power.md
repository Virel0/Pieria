# VP9 on the processor against ffmpeg on the small x86-64 machine, 2026-12-29

On the small x86-64 machine the decode of an 8-bit film went from 1.03 times ffmpeg's wall time to
0.96, and that of a 10-bit one from 1.11 to 0.95, in about half of ffmpeg's memory. So VP9 meets
ffmpeg's time there at both depths. It still takes more processor time than ffmpeg does: ffmpeg
leaves more of the four cores idle.

## Method

The x86-64 machine, ffmpeg (its own VP9 decoder) and the files are those of
`2026-12-28-vp9-cpu-ten-bits.md`: four cores, SSE4.2 and no AVX, and films of 1920x818. The jobs are
`pieria gpu-decode IN -o /dev/null --api cpu` against `ffmpeg -i IN -map 0:v:0 -f rawvideo /dev/null`,
and `pieria black-frames IN --api cpu` against ffmpeg's `fps=1,scale=160:-2,format=gray,blackframe`.
Both at their default threads, glibc builds, the machine idle when a set began, the builds before and
after and ffmpeg in turns, five runs each and seven for the 8-bit decode.

## The jobs

The least wall time and the median, then the least processor time, then the largest peak memory.

| File | Job | Before | After | ffmpeg | Ratio before | Ratio after |
|---|---|---|---|---|---:|---:|
| 8 bits | decode | 2.72, 2.72 s (10.3), 63 MiB | 2.51, 2.52 s (9.6), 64 MiB | 2.61, 2.63 s (8.4), 122 MiB | 1.03 | 0.96 |
| 8 bits | credits search | 1.75, 1.76 s (6.4), 57 MiB | 1.68, 1.68 s (6.1), 58 MiB | 2.33, 2.35 s (7.0), 85 MiB | 0.75 | 0.71 |
| 8 bits, adapting | decode | 2.26, 2.27 s (8.0), 53 MiB | 2.09, 2.11 s (7.5), 55 MiB | 2.20, 2.21 s (5.7), 128 MiB | 1.03 | 0.95 |
| 10 bits | decode | 4.81, 4.82 s (18.7), 97 MiB | 4.09, 4.11 s (15.8), 96 MiB | 4.33, 4.34 s (14.7), 176 MiB | 1.11 | 0.95 |

The ratios are of the medians. The decoded bytes are the same before and after.

## Each step

The decoder alone with no picture kept, at the default threads, the least and the median, and the
cycles of one thread, thousand millions.

| Step | 8 bits | cycles | 10 bits | cycles |
|---|---|---:|---|---:|
| Before | 2.71, 2.72 s | 26.31 | 4.79, 4.81 s | 45.58 |
| Frames handed on past the caches | 2.59, 2.61 s | 25.27 | 4.63, 4.64 s | 44.65 |
| The boolean decoder's state in registers | 2.58, 2.58 s | 25.05 | 4.61, 4.62 s | 44.34 |
| Its shift from a table | 2.56, 2.57 s | 24.92 | 4.58, 4.59 s | 44.12 |
| The loop filter's edges compiled with the instructions | 2.50, 2.54 s | 24.31 | 4.11, 4.13 s | 38.57 |

- **Past the caches:** writing a frame out as NV12 or P010 went through the caches, which are smaller
  than the picture: every line written was read from memory first, and pushed out lines the decoder
  still wanted. Whole cache lines now go straight to memory (`docs/decisions/simd.md`).
- **The boolean decoder:** taking in more bytes was a function of the decoder's address, so a loop
  that reads kept the range, the value and the count of bits in memory and waited for its own stores
  at every read. That function now takes the three and gives them back, in registers. This processor
  has no instruction that counts leading zeros, only three that wait for each other, so the shift
  that follows from the range comes from a table of 256 bytes.
- **The loop filter:** the compiler had made the filtering of one pair of edges a function of its own,
  compiled for any x86-64, in which every instruction of the lanes was a call. It is compiled for
  SSE4.1 now (`Lanes::within`). At 10 bits the filter was the first item of the profile, so the gain
  is largest there.

## What is left

- **12 bits** wasn't measured again. The last note has it at 1.4 times ffmpeg's time; it shares the
  10-bit code.
- **Processor time** is still 1.08 times ffmpeg's at 10 bits, 1.15 at 8 and 1.31 on the stream whose
  probabilities adapt after each frame.
- **aarch64** wasn't timed here. The writing past the caches is x86-64's alone.
