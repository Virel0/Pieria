# AV1 decoding on the processor, frames on worker threads, 2026-12-24

`pieria-av1dec` on worker threads (`docs/decisions/av1-cpu-decoder.md`) against dav1d and
ffmpeg's AV1 decoding (which is dav1d), each at the threads it takes by default, and on one
thread before and after.

## Method

The streams, machines and small program are those of `2026-12-23-av1-cpu-one-thread.md`. Pieria
ran with `pieria_av1dec::default_threads`' count, 5 on x86-64 and 12 on aarch64; dav1d as
`dav1d --muxer yuv -o /dev/null` and ffmpeg as `ffmpeg -c:v libdav1d -i IN -f null -`. They
took turns, five runs each at the default counts and three otherwise. The tables give the
median wall time, the median processor time and the largest peak memory.

- **x86-64:** four cores, SSE4.2 and no AVX, load average below 1 as each set of runs
  began.
- **aarch64:** 16 cores. Other work kept the load average between 5 and 8, so these times are
  provisional.

## Default threads

x86-64:

| | Pieria | dav1d | ffmpeg | Pieria's wall time against ffmpeg's |
|---|---|---|---|---|
| Flat | 0.461 s, 1.65 s, 94 MB | 0.232 s, 0.55 s, 59 MB | 0.325 s, 0.60 s, 109 MB | 1.42 |
| Noisy | 0.620 s, 2.11 s, 99 MB | 0.254 s, 0.67 s, 59 MB | 0.350 s, 0.73 s, 108 MB | 1.77 |
| Zoom | 0.658 s, 2.14 s, 98 MB | 0.301 s, 0.72 s, 59 MB | 0.406 s, 0.79 s, 108 MB | 1.62 |
| Intra | 0.456 s, 1.72 s, 75 MB | 0.136 s, 0.51 s, 36 MB | 0.239 s, 0.61 s, 86 MB | 1.91 |
| Zoom, 10 bits | 0.769 s, 2.68 s, 146 MB | 0.419 s, 1.03 s, 104 MB | 0.524 s, 1.06 s, 157 MB | 1.47 |
| Grain, 10 bits | 0.560 s, 1.96 s, 159 MB | 0.258 s, 0.76 s, 111 MB | 0.362 s, 0.83 s, 164 MB | 1.55 |
| High rate | 2.050 s, 6.25 s, 194 MB | 1.611 s, 2.27 s, 63 MB | 1.766 s, 2.41 s, 114 MB | 1.16 |

aarch64:

| | Pieria | dav1d | ffmpeg | Pieria's wall time against ffmpeg's |
|---|---|---|---|---|
| Flat | 0.082 s, 0.42 s, 109 MB | 0.092 s, 0.29 s, 85 MB | 0.115 s, 0.31 s, 102 MB | 0.71 |
| Noisy | 0.094 s, 0.54 s, 143 MB | 0.094 s, 0.32 s, 86 MB | 0.119 s, 0.34 s, 102 MB | 0.79 |
| Zoom | 0.111 s, 0.58 s, 159 MB | 0.092 s, 0.30 s, 86 MB | 0.120 s, 0.33 s, 103 MB | 0.93 |
| Intra | 0.055 s, 0.45 s, 128 MB | 0.026 s, 0.21 s, 62 MB | 0.052 s, 0.24 s, 82 MB | 1.06 |
| Zoom, 10 bits | 0.120 s, 0.69 s, 217 MB | 0.121 s, 0.40 s, 150 MB | 0.151 s, 0.43 s, 171 MB | 0.79 |
| Grain, 10 bits | 0.096 s, 0.52 s, 223 MB | 0.070 s, 0.30 s, 148 MB | 0.102 s, 0.33 s, 170 MB | 0.94 |
| High rate | 0.585 s, 1.98 s, 202 MB | 0.612 s, 1.19 s, 88 MB | 0.675 s, 1.26 s, 118 MB | 0.87 |

## How many threads

The seven streams together, wall time, and the range of their peaks:

| Workers | x86-64, 4 cores | aarch64, 16 cores |
|---|---|---|
| 4 | 5.65 s, 65 to 163 MB | |
| 5 | 5.57 s, 75 to 194 MB | |
| 6 | 5.53 s, 82 to 197 MB | |
| 8 | | 1.22 s, 99 to 217 MB |
| 12 | | 1.14 s, 109 to 223 MB |
| 16 | | 1.12 s, 109 to 246 MB |

## One thread

x86-64, seconds and peak MB, before (reading apart from painting, one frame after another) and
with this change, which starts no thread there:

| | Before | This change |
|---|---|---|
| Flat | 1.39, 46 MB | 1.40, 47 MB |
| Noisy | 1.81, 47 MB | 1.83, 46 MB |
| Zoom | 1.85, 46 MB | 1.86, 46 MB |
| Intra | 1.53, 23 MB | 1.59, 23 MB |
| Zoom, 10 bits | 2.31, 80 MB | 2.28, 80 MB |
| Grain, 10 bits | 1.65, 78 MB | 1.66, 79 MB |
| High rate | 5.84, 68 MB | 5.96, 68 MB |

Together 16.38 s and 16.58 s, 1.2 % more; the intra stream alone 4 % more.

## What this says

- On x86-64 five workers take a third of the time of one. The speed rule
  (`docs/decisions/speed-and-memory.md`) is met for memory on every stream but the one of a
  high rate, and not for time: 1.2 to 1.9 times ffmpeg's. The workers keep the four
  processors 81 to 94 % busy, or 76 % at the high rate, so most of what is left is work, not
  waiting: Pieria uses 2.3 to 2.9 times ffmpeg's processor time.
- On aarch64 it takes less time than ffmpeg on every stream but the intra one, and 7 to 71 %
  more memory.
- At the high rate reading is most of the work, and each frame's reading waits for the one
  before, so more workers help little. Reading coefficients faster is the next step.
