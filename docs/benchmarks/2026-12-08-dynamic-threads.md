# The default thread count from free cores, 2026-12-08

`pieria loudness`, `silence` and `convert` now run on `Threads::free()` when `--threads` isn't
given: every core of an idle machine, the cores left free when other work runs, at least 1
(`docs/decisions/threads.md`). Before, they ran on `Threads::default()`, at most 4 threads.
These runs check that the new default is no slower than ffmpeg's, that it gains where cores are
free, and that it leaves room for work already running.

## Method

The matrix's generated files (`docs/benchmarks/2026-12-07-matrix.md`): 5 minutes of 44.1 kHz
stereo as ALAC (`alac.m4a`), WavPack (`wv.wv`) and FLAC (`cd.flac`), and 5.1 AC-3
(`surround.ac3`). Pieria is this branch, built as a static `x86_64-unknown-linux-musl` release.
Each command started through GNU time, the five commands of a row taking turns, 5 runs each,
the first not counted: the median wall time, the median processor time in brackets, and the
largest peak memory of the other four. Outputs went to files that were removed afterwards. The
ffmpeg commands are the same jobs: `-af ebur128=peak=true` for loudness,
`-af silencedetect=n=-60dB:d=2` for silence, and the `alac`, `eac3` (640 kb/s) and `libmp3lame`
(192 kb/s) encoders, with `-threads 1` before and after `-i` for one thread.

The second part runs an x264 encode beside Pieria: `ffmpeg -f lavfi -i
testsrc2=s=1920x1080:r=30 -frames:v N -c:v libx264 -preset medium -f null -`, one copy or three
at once, while `pieria convert cd.flac OUT --to alac` runs in a loop. The figure is the encode's
mean wall time over two runs, and how much longer it took than alone. `SCHED_IDLE` is Linux's
lowest priority, set with `chrt -i 0`.

## Results

AVX-512 x86-64 (8 cores, 2 hardware threads each, so 16 logical processors), ffmpeg 7.0.2, run
only while its 1-minute load was under 1.0 and no other ffmpeg ran. On the idle machine the
default comes to its 8 cores:

| Job | Pieria default (`free`) | `--threads 4` (the old default) | `--threads 1` | ffmpeg default | ffmpeg `-threads 1` |
|---|---|---|---|---|---|
| loudness, alac.m4a | 323 ms (620 ms), 6 MiB | 352 ms (650 ms), 6 MiB | 617 ms (610 ms), 2 MiB | 680 ms (1195 ms), 22 MiB | 671 ms (1125 ms), 19 MiB |
| loudness, wv.wv | 333 ms (685 ms), 13 MiB | 342 ms (685 ms), 11 MiB | 641 ms (630 ms), 2 MiB | 672 ms (1120 ms), 21 MiB | 668 ms (1055 ms), 19 MiB |
| loudness, cd.flac | 329 ms (505 ms), 14 MiB | 320 ms (460 ms), 12 MiB | 401 ms (390 ms), 4 MiB | 672 ms (940 ms), 22 MiB | 671 ms (885 ms), 19 MiB |
| loudness, surround.ac3 | 582 ms (770 ms), 7 MiB | 556 ms (745 ms), 7 MiB | 721 ms (710 ms), 3 MiB | 868 ms (1035 ms), 28 MiB | 854 ms (1020 ms), 28 MiB |
| silence, cd.flac | 20 ms (140 ms), 11 MiB | 24 ms (110 ms), 8 MiB | 88 ms (80 ms), 3 MiB | 49 ms (355 ms), 16 MiB | 159 ms (240 ms), 14 MiB |
| convert cd.flac to alac | 148 ms (815 ms), 19 MiB | 177 ms (645 ms), 14 MiB | 601 ms (550 ms), 4 MiB | 552 ms (810 ms), 18 MiB | 559 ms (755 ms), 15 MiB |
| convert cd.flac to eac3 640k | 119 ms (780 ms), 17 MiB | 164 ms (635 ms), 14 MiB | 550 ms (530 ms), 4 MiB | 294 ms (570 ms), 18 MiB | 285 ms (515 ms), 15 MiB |
| convert cd.flac to mp3 192k | 524 ms (1960 ms), 17 MiB | 558 ms (1590 ms), 14 MiB | 1337 ms (1310 ms), 6 MiB | 2114 ms (2415 ms), 18 MiB | 2089 ms (2325 ms), 15 MiB |

Beside x264 (600 frames), which used 10.2 processors alone as one encode and 14.9 as three:

| Co-runner | Alone | Default | `--threads 4` | `--threads 16` | Default, `SCHED_IDLE` | `--threads 4`, `SCHED_IDLE` |
|---|---|---|---|---|---|---|
| one encode | 1.87 s | 2.27 s (+21 %) | 2.30 s (+23 %) | 2.70 s (+44 %) | 2.27 s (+21 %) | 2.30 s (+23 %) |
| three encodes | 4.74 s | 5.04 s (+6 %) | 5.28 s (+11 %) | 5.78 s (+22 %) | 4.94 s (+4 %) | 5.02 s (+6 %) |

Low-power x86-64 (4 cores, SSE4.2), ffmpeg 9.1. On the idle machine the default comes to its 4
cores, as the old default did:

| Job | Pieria default (`free`) | `--threads 4` (the old default) | `--threads 1` | ffmpeg default | ffmpeg `-threads 1` |
|---|---|---|---|---|---|
| loudness, alac.m4a | 1238 ms (2240 ms), 7 MiB | 1235 ms (2240 ms), 7 MiB | 2349 ms (2330 ms), 3 MiB | 2651 ms (4110 ms), 55 MiB | 2632 ms (4050 ms), 54 MiB |
| loudness, wv.wv | 1149 ms (2085 ms), 13 MiB | 1201 ms (2135 ms), 13 MiB | 1970 ms (1955 ms), 3 MiB | 2645 ms (3925 ms), 54 MiB | 2633 ms (3870 ms), 54 MiB |
| loudness, cd.flac | 1052 ms (1460 ms), 15 MiB | 1050 ms (1460 ms), 15 MiB | 1344 ms (1325 ms), 4 MiB | 2649 ms (3380 ms), 55 MiB | 2625 ms (3315 ms), 54 MiB |
| loudness, surround.ac3 | 1764 ms (2410 ms), 10 MiB | 1764 ms (2415 ms), 10 MiB | 2356 ms (2340 ms), 4 MiB | 4329 ms (5325 ms), 64 MiB | 4342 ms (5335 ms), 64 MiB |
| silence, cd.flac | 143 ms (460 ms), 13 MiB | 140 ms (455 ms), 13 MiB | 348 ms (330 ms), 4 MiB | 332 ms (825 ms), 52 MiB | 528 ms (780 ms), 52 MiB |
| convert cd.flac to alac | 977 ms (2830 ms), 18 MiB | 976 ms (2835 ms), 18 MiB | 2575 ms (2535 ms), 4 MiB | 1721 ms (2330 ms), 53 MiB | 1709 ms (2300 ms), 53 MiB |
| convert cd.flac to eac3 640k | 734 ms (2260 ms), 17 MiB | 728 ms (2260 ms), 17 MiB | 2019 ms (1985 ms), 5 MiB | 767 ms (1405 ms), 55 MiB | 770 ms (1370 ms), 55 MiB |
| convert cd.flac to mp3 192k | 2137 ms (6235 ms), 17 MiB | 2168 ms (6240 ms), 17 MiB | 5425 ms (5380 ms), 6 MiB | 6586 ms (7440 ms), 53 MiB | 6587 ms (7420 ms), 53 MiB |

Beside x264 (150 frames), which used 3.2 processors alone as one encode and 3.9 as three. This
machine runs a daemon that lowers the priority of any program named `ffmpeg`, so the encode ran
under another name:

| Co-runner | Alone | Default | `--threads 4` | `--threads 16` | Default, `SCHED_IDLE` | `--threads 4`, `SCHED_IDLE` |
|---|---|---|---|---|---|---|
| one encode | 3.72 s | 4.60 s (+24 %) | 5.37 s (+44 %) | 7.98 s (+114 %) | 4.58 s (+23 %) | 5.42 s (+46 %) |
| three encodes | 9.88 s | 10.54 s (+7 %) | 12.20 s (+24 %) | 15.07 s (+53 %) | 10.54 s (+7 %) | 12.22 s (+24 %) |

## What they show

- **At the defaults Pieria is faster than ffmpeg on every job here on both machines.** The
  closest is E-AC-3 on the low-power machine: 734 ms against 767 ms.
- **On the idle 16-processor machine the new default gains most on the encoders:** E-AC-3
  119 ms against 164 ms at 4 threads, ALAC 148 ms against 177 ms, MP3 524 ms against 558 ms.
  Loudness gains nothing past 2 threads, as its measuring runs on the calling thread.
- **It costs little time to decide on an idle machine:** silence on `cd.flac` takes 20 ms,
  against 24 ms at 4 threads and ffmpeg's 49 ms. Before the runnable-thread check, the 50 ms
  watch alone made it 72 ms.
- **Beside other work it gives way.** With one encode leaving processors idle, the default
  slowed it by 21 % on the 16-processor machine, against 44 % at 16 threads, and by 24 % on
  the low-power machine, against 44 % at 4 threads. With three encodes filling the machine, it
  slowed them by 6 % and 7 %, against 11 % and 24 % at 4 threads.
- **A lower priority helped only on the full 16-processor machine:** 4 % instead of 6 % there.
  Under one encode it changed nothing, as Pieria's threads ran on processors the encode left
  idle. On the low-power machine it changed nothing at all, perhaps because of that daemon.
- **Memory stays small,** at most 19 MiB at the default, but one job passes ffmpeg's peak: the
  ALAC encode on the 16-processor machine, 19 MiB on 8 threads against ffmpeg's 18 MiB (14 MiB
  on 4). Every other job stays at or under ffmpeg's.
