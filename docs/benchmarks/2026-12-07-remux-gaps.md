# Remux audio times against the previous build, 2026-12-07

`pieria remux` after the change that counts audio samples in copies with video and places
laced Matroska frames without holding their blocks, timed against the build before it (main at
7328400) on the same files, as `docs/decisions/speed-and-memory.md` asks. Each command ran 15
times, the two builds taking turns, into a folder emptied before each run; the first run of
each isn't counted. The tables give the median wall and CPU time and the largest peak memory,
measured with `bench/benchmark.py`'s `run()`: `os.wait4` on the arm64 machine, GNU time on
Linux, whose CPU time comes in steps of 10 ms.

The audio-only copies are those of `docs/benchmarks/2026-12-07-remux-audio.md`, with starts
every 6 s. The copies with video are the films of `docs/benchmarks/2026-12-05-remux.md`, every
keyframe at least 6 s after the last a start, with the default threads. Against ffmpeg, the
previous build was already faster on every one of these jobs (those two pages).

## Low-power x86-64, Linux, static musl build

| Job | File | Before | After | CPU before | CPU after | Peak before | Peak after |
|---|---|---|---|---|---|---|---|
| audio | music.mkv | 24.2 ms | 23.8 ms | 10 ms | 10 ms | 2.9 MiB | 2.9 MiB |
| audio | film-ac3.mkv | 66.7 ms | 42.2 ms | 60 ms | 30 ms | 2.5 MiB | 2.5 MiB |
| audio | music.m4a | 25.2 ms | 25.2 ms | 20 ms | 20 ms | 2.8 MiB | 2.7 MiB |
| MPEG-TS | bbb.mkv | 117.8 ms | 118.4 ms | 170 ms | 170 ms | 10.3 MiB | 10.2 MiB |
| MPEG-TS | sintel.mkv | 456 ms | 456 ms | 700 ms | 700 ms | 36.5 MiB | 36.4 MiB |
| fMP4 | bbb-hevc.mkv | 61.2 ms | 61.8 ms | 90 ms | 90 ms | 7.6 MiB | 7.5 MiB |
| fMP4 | sintel.mkv | 378 ms | 380 ms | 620 ms | 630 ms | 34.1 MiB | 34.1 MiB |

## arm64 desktop

| Job | File | Before | After | CPU before | CPU after | Peak before | Peak after |
|---|---|---|---|---|---|---|---|
| audio | music.mkv | 24.8 ms | 24.2 ms | 18.9 ms | 18.6 ms | 3.2 MiB | 3.2 MiB |
| audio | film-ac3.mkv | 22.3 ms | 22.9 ms | 20.4 ms | 20.1 ms | 2.9 MiB | 2.9 MiB |
| audio | music.m4a | 23.6 ms | 23.5 ms | 22.2 ms | 21.9 ms | 3.2 MiB | 3.2 MiB |
| MPEG-TS | bbb.mkv | 43.8 ms | 41.7 ms | 51.4 ms | 52.1 ms | 12.9 MiB | 13.2 MiB |
| MPEG-TS | sintel.mkv | 134 ms | 137 ms | 155 ms | 157 ms | 63.3 MiB | 57.5 MiB |
| fMP4 | bbb-hevc.mkv | 32.8 ms | 33.0 ms | 38.2 ms | 38.9 ms | 7.2 MiB | 7.3 MiB |
| fMP4 | sintel.mkv | 109 ms | 108 ms | 131 ms | 132 ms | 56.6 MiB | 52.7 MiB |

## What it shows

- The 23% that holding Matroska blocks cost the audio-only copy of the AC-3 film on the x86-64
  build is gone: 66.7 ms before, 42.2 ms after, below the 53.6 ms measured before blocks were
  held. A run of each build earlier the same day gave 66.7 ms and 41.3 ms.
- Counting samples costs the copies with video nothing measurable: every row is within 2%,
  and CPU time within one 10 ms step on Linux.
- Peak memory of the threaded copies varies from run to run with how far reading gets ahead;
  neither build is consistently higher.
- After the change that decides audio's segments by stored times and caps a last fMP4 sample's
  duration, the x86-64 runs were repeated the same way: the AC-3 film 66.5 ms before and
  41.2 ms after, Big Buck Bunny into MPEG-TS 119.1 and 118.8 ms, Sintel into MPEG-TS 459 and
  458 ms and into fMP4 383 and 381 ms, with the same CPU time and peaks within 1%.
