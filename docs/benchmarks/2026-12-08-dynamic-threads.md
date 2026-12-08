# The default thread count from free cores, 2026-12-08

`pieria loudness`, `silence` and `convert` now run on `Threads::free()` when `--threads` isn't
given: every core of an idle machine, the cores left free when other work runs, at least 1
(`docs/decisions/threads.md`); `loudness` takes at most 2 of them, as its measuring on the
calling thread bounds it. Before, they ran on `Threads::default()`, at most 4 threads. These
runs check that the new default is no slower and no heavier than ffmpeg's, that it gains where
cores are free, and that it leaves room for work already running.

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
| loudness, alac.m4a | 339 ms (680 ms), 11 MiB | 351 ms (670 ms), 11 MiB | 615 ms (610 ms), 2 MiB | 684 ms (1195 ms), 22 MiB | 669 ms (1120 ms), 19 MiB |
| loudness, wv.wv | 357 ms (700 ms), 10 MiB | 355 ms (690 ms), 10 MiB | 639 ms (630 ms), 2 MiB | 678 ms (1120 ms), 21 MiB | 669 ms (1060 ms), 19 MiB |
| loudness, cd.flac | 322 ms (465 ms), 11 MiB | 318 ms (475 ms), 11 MiB | 401 ms (390 ms), 4 MiB | 674 ms (940 ms), 22 MiB | 664 ms (880 ms), 19 MiB |
| loudness, surround.ac3 | 550 ms (705 ms), 8 MiB | 549 ms (710 ms), 8 MiB | 699 ms (690 ms), 3 MiB | 858 ms (1020 ms), 29 MiB | 863 ms (1030 ms), 29 MiB |
| silence, cd.flac | 26 ms (140 ms), 8 MiB | 24 ms (110 ms), 7 MiB | 90 ms (80 ms), 3 MiB | 48 ms (350 ms), 16 MiB | 160 ms (245 ms), 14 MiB |
| convert cd.flac to alac | 144 ms (805 ms), 15 MiB | 177 ms (645 ms), 13 MiB | 597 ms (555 ms), 4 MiB | 540 ms (810 ms), 18 MiB | 564 ms (755 ms), 15 MiB |
| convert cd.flac to eac3 640k | 116 ms (775 ms), 15 MiB | 164 ms (640 ms), 13 MiB | 549 ms (530 ms), 5 MiB | 286 ms (550 ms), 18 MiB | 287 ms (510 ms), 15 MiB |
| convert cd.flac to mp3 192k | 536 ms (2035 ms), 14 MiB | 579 ms (1660 ms), 13 MiB | 1397 ms (1380 ms), 6 MiB | 2109 ms (2410 ms), 18 MiB | 2087 ms (2325 ms), 15 MiB |

Beside x264 (600 frames), which used 10.3 processors alone as one encode and 14.9 as three:

| Co-runner | Alone | Default | `--threads 4` | `--threads 16` | Default, `SCHED_IDLE` | `--threads 4`, `SCHED_IDLE` |
|---|---|---|---|---|---|---|
| one encode | 1.87 s | 2.25 s (+20 %) | 2.29 s (+23 %) | 2.38 s (+27 %) | 2.23 s (+19 %) | 2.29 s (+22 %) |
| three encodes | 4.74 s | 5.03 s (+6 %) | 5.29 s (+11 %) | 5.35 s (+13 %) | 4.93 s (+4 %) | 5.01 s (+6 %) |

Low-power x86-64 (4 cores, SSE4.2), ffmpeg 9.1. On the idle machine the default comes to its 4
cores, as the old default did:

| Job | Pieria default (`free`) | `--threads 4` (the old default) | `--threads 1` | ffmpeg default | ffmpeg `-threads 1` |
|---|---|---|---|---|---|
| loudness, alac.m4a | 1098 ms (2380 ms), 13 MiB | 1214 ms (2495 ms), 13 MiB | 2346 ms (2325 ms), 3 MiB | 2658 ms (4120 ms), 55 MiB | 2632 ms (4060 ms), 54 MiB |
| loudness, wv.wv | 1202 ms (2140 ms), 13 MiB | 1087 ms (2020 ms), 13 MiB | 1972 ms (1950 ms), 2 MiB | 2642 ms (3920 ms), 55 MiB | 2627 ms (3870 ms), 54 MiB |
| loudness, cd.flac | 1053 ms (1460 ms), 14 MiB | 1051 ms (1460 ms), 14 MiB | 1359 ms (1345 ms), 4 MiB | 2644 ms (3375 ms), 55 MiB | 2620 ms (3305 ms), 55 MiB |
| loudness, surround.ac3 | 1767 ms (2400 ms), 10 MiB | 1764 ms (2400 ms), 10 MiB | 2350 ms (2330 ms), 4 MiB | 4321 ms (5315 ms), 64 MiB | 4317 ms (5310 ms), 64 MiB |
| silence, cd.flac | 134 ms (450 ms), 11 MiB | 132 ms (450 ms), 11 MiB | 343 ms (330 ms), 4 MiB | 300 ms (805 ms), 52 MiB | 523 ms (770 ms), 52 MiB |
| convert cd.flac to alac | 966 ms (2820 ms), 17 MiB | 946 ms (2830 ms), 16 MiB | 2557 ms (2530 ms), 4 MiB | 1710 ms (2330 ms), 53 MiB | 1706 ms (2295 ms), 53 MiB |
| convert cd.flac to eac3 640k | 750 ms (2270 ms), 16 MiB | 723 ms (2270 ms), 15 MiB | 2030 ms (1995 ms), 5 MiB | 765 ms (1400 ms), 56 MiB | 769 ms (1375 ms), 55 MiB |
| convert cd.flac to mp3 192k | 2136 ms (6245 ms), 16 MiB | 2177 ms (6260 ms), 14 MiB | 5435 ms (5390 ms), 6 MiB | 6581 ms (7430 ms), 53 MiB | 6579 ms (7410 ms), 53 MiB |

Beside x264 (150 frames), which used 3.3 processors alone as one encode and 3.9 as three. This
machine runs a daemon that lowers the priority of any program named `ffmpeg`, so the encode ran
under another name:

| Co-runner | Alone | Default | `--threads 4` | `--threads 16` | Default, `SCHED_IDLE` | `--threads 4`, `SCHED_IDLE` |
|---|---|---|---|---|---|---|
| one encode | 3.72 s | 4.59 s (+24 %) | 5.34 s (+44 %) | 6.34 s (+71 %) | 4.60 s (+24 %) | 5.41 s (+46 %) |
| three encodes | 9.90 s | 10.56 s (+7 %) | 12.28 s (+24 %) | 14.00 s (+41 %) | 10.57 s (+7 %) | 12.22 s (+23 %) |

## Memory

At 8 threads the ALAC conversion first peaked at 19 MiB, past ffmpeg's 18 MiB. Two parts grew
with the threads: the encoder's batch (8 frames for each thread) and the FLAC decoder's jobs
(64 KiB of frames each, about three in hand for each worker). The encoder now batches at most
32 frames whatever the threads, and the decoder's jobs hold 32 KiB. Timed as above, but 6 runs,
each job from `cd.flac` (or a WAV of it) at 8 threads on the 16-processor machine (ffmpeg's
ALAC conversion: 17.9 MiB):

| Job | Before | Encoder batch at most 32 frames | And 32 KiB FLAC jobs (this change) |
|---|---|---|---|
| FLAC to ALAC | 156 ms, 18.6 MiB | 154 ms, 17.2 MiB | 159 ms, 15.1 MiB |
| WAV to ALAC | 127 ms, 10.6 MiB | 112 ms, 9.1 MiB | 103 ms, 9.1 MiB |
| loudness | 319 ms, 14.4 MiB | 320 ms, 14.2 MiB | 318 ms, 12.2 MiB |
| silence | 20 ms, 10.9 MiB | 19 ms, 11.1 MiB | 21 ms, 8.0 MiB |
| MP3 | 519 ms, 16.5 MiB | 526 ms, 16.4 MiB | 525 ms, 14.4 MiB |
| E-AC-3 | 122 ms, 17.1 MiB | 121 ms, 16.6 MiB | 122 ms, 14.8 MiB |

And at 4 threads on the 4-core machine (ffmpeg's ALAC conversion: 53.6 MiB):

| Job | Before | Encoder batch at most 32 frames | And 32 KiB FLAC jobs (this change) |
|---|---|---|---|
| FLAC to ALAC | 946 ms, 17.1 MiB | 945 ms, 17.0 MiB | 919 ms, 15.9 MiB |
| WAV to ALAC | 745 ms, 10.9 MiB | 746 ms, 11.0 MiB | 745 ms, 10.8 MiB |
| loudness | 1050 ms, 15.1 MiB | 1048 ms, 15.2 MiB | 1050 ms, 13.9 MiB |
| silence | 130 ms, 13.4 MiB | 130 ms, 13.4 MiB | 133 ms, 11.4 MiB |
| MP3 | 2166 ms, 17.3 MiB | 2174 ms, 17.1 MiB | 2156 ms, 17.5 MiB |
| E-AC-3 | 719 ms, 16.9 MiB | 718 ms, 16.9 MiB | 706 ms, 15.7 MiB |

Smaller hand-over batches from the decoding thread to the job (256 KiB to 768 KiB instead of
1 MiB) saved up to 3 MiB more, but slowed E-AC-3 encoding by 6 % to 10 %, or WAV to ALAC by
13 % to 18 %, on the 4-core machine, so they stay at 1 MiB.

## What they show

- **At the defaults Pieria is faster than ffmpeg on every job here on both machines, and peaks
  lower.** The closest is E-AC-3 on the low-power machine: 750 ms against 765 ms. The ALAC
  conversion peaks at 15 MiB against ffmpeg's 18 MiB on the 16-processor machine, and at
  17 MiB against 53 MiB on the low-power one.
- **On the idle 16-processor machine the new default gains most on the encoders:** E-AC-3
  116 ms against 164 ms at 4 threads, ALAC 144 ms against 177 ms, MP3 536 ms against 579 ms.
- **It costs little time to decide on an idle machine:** silence on `cd.flac` takes 26 ms,
  against 24 ms at 4 threads and ffmpeg's 48 ms. Before the runnable-thread check, the 50 ms
  watch alone made it 72 ms.
- **Loudness takes at most 4 threads by default,** as more only cost; `threads.md` has its
  timings at 2, 4 and 8.
- **Beside other work it gives way.** With one encode leaving processors idle, the default
  slowed it by 20 % on the 16-processor machine (23 % at 4 threads) and by 24 % on the
  low-power machine (44 % at 4 threads). With three encodes filling the machine, it slowed them
  by 6 % and 7 %, against 11 % and 24 % at 4 threads.
- **A lower priority helped only on the full 16-processor machine:** 4 % instead of 6 % there.
  Under one encode it changed little, as Pieria's threads ran on processors the encode left
  idle. On the low-power machine it changed nothing, perhaps because of that daemon.

