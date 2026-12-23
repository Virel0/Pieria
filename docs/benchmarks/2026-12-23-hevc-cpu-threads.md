# HEVC decoding on the processor, pictures on worker threads, 2026-12-23

`pieria-hevc` and ffmpeg's HEVC decoder at the threads each takes by default: one more than the
processors, at most 16 (`docs/observations/hevc-threads.md`).

## Method

The streams, machines and small program are those of `2026-12-23-hevc-cpu-one-thread.md`, with
the vector code of `2026-12-23-hevc-cpu-sse41.md`. Pieria ran with
`pieria_hevc::default_threads`' count, 5 on x86-64 and 16 on aarch64; ffmpeg ran as
`ffmpeg -i IN -f null -`. The two took turns, nine runs each. The tables give the median wall time, the
median processor time and the largest peak memory.

The load average was 1.4 to 3.2 on x86-64, from these runs themselves. On aarch64 other work
kept it between 3.4 and 4.9, so those times are provisional.

## Results

x86-64, 4 cores, no AVX:

| | Pieria | ffmpeg | Pieria's wall time against ffmpeg's |
|---|---|---|---|
| Flat, 8 bits | 0.642 s, 2.32 s, 48 MB | 0.593 s, 1.57 s, 117 MB | 1.08 |
| Noisy, 8 bits | 0.783 s, 2.80 s, 49 MB | 0.642 s, 1.98 s, 112 MB | 1.22 |
| Intra, 8 bits | 0.453 s, 1.70 s, 37 MB | 0.367 s, 1.00 s, 90 MB | 1.23 |
| 10 bits | 0.917 s, 3.39 s, 88 MB | 0.769 s, 2.40 s, 149 MB | 1.19 |

aarch64, 16 cores:

| | Pieria | ffmpeg | Pieria's wall time against ffmpeg's |
|---|---|---|---|
| Flat, 8 bits | 0.120 s, 0.63 s, 91 MB | 0.220 s, 0.53 s, 158 MB | 0.55 |
| Noisy, 8 bits | 0.086 s, 0.89 s, 95 MB | 0.144 s, 0.65 s, 166 MB | 0.60 |
| Intra, 8 bits | 0.069 s, 0.62 s, 79 MB | 0.109 s, 0.47 s, 124 MB | 0.63 |
| 10 bits | 0.093 s, 0.92 s, 173 MB | 0.262 s, 1.74 s, 232 MB | 0.35 |

One thread takes what it took before this change, within 2 %, and 1 to 2 MB less.

## What this says

On aarch64 the speed rule (`docs/decisions/speed-and-memory.md`) is met. On x86-64 it is met for
memory, 41 to 59 % of ffmpeg's, but not for time: 8 to 23 % more than ffmpeg's. Pieria's threads
keep the processors busy, so what is left there is work, not waiting: it uses 1.4 to 1.7 times
ffmpeg's processor time.
