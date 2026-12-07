# Audio-only remux against ffmpeg, 2026-12-07

`pieria remux FILE DIR --audio 0 --starts ...` against ffmpeg's HLS copy of the same audio with
Melete's copy options and no video, as `docs/decisions/speed-and-memory.md` asks:

```sh
ffmpeg -hide_banner -nostdin -v error -y -copyts -i file:FILE -map 0:a:0 -sn -dn \
  -max_muxing_queue_size 2048 -c:a copy -avoid_negative_ts disabled \
  -hls_segment_options avoid_negative_ts=disabled -f hls -hls_time 6 -hls_list_size 0 \
  -hls_segment_type mpegts -start_number 0 -hls_segment_filename DIR/seg%d.ts DIR/ffmpeg.m3u8
```

Pieria was given the starts ffmpeg's `-hls_time 6` cuts at, the first frame's time and every
6 s after, so both wrote the same segments. Each command ran 8 times, the two taking turns,
into a folder emptied before each run, on the machine's disk. The first run of each isn't
counted. The tables give the median wall and CPU time (user and system) and the largest peak
memory, measured with `bench/benchmark.py`'s `run()`: `os.wait4` on the arm64 machine, GNU
time on Linux.

## Files

Pink noise with two tones (`anoisesrc` and `aevalsrc`), encoded by ffmpeg. They aren't
committed.

| File | What | Size | Segments |
|---|---|---|---|
| `music.m4a` | 4 min of stereo AAC at 44.1 kHz, 256 kbit/s | 7.7 MB | 41 |
| `music.mkv` | the same copied into Matroska, so its frames are timed by counting samples | 7.8 MB | 41 |
| `film-ac3.mkv` | 4 min of 5.1 AC-3 at 48 kHz, 448 kbit/s | 13.5 MB | 40 |
| `film-eac3.mp4` | 4 min of 5.1 E-AC-3 at 48 kHz, 640 kbit/s | 19.2 MB | 40 |
| `book.m4a` | 60 min of mono AAC at 22.05 kHz, 64 kbit/s | 29.2 MB | 601 |

Every segment of every file, written by both, was the same byte for byte once ffmpeg's service
description table was taken out, and every length in the lists matched.

## arm64 desktop, ffmpeg 9.0.2

| File | Pieria | ffmpeg | Pieria CPU | ffmpeg CPU | Pieria peak | ffmpeg peak |
|---|---|---|---|---|---|---|
| music.m4a | 26.8 ms | 57.8 ms | 23.5 ms | 65.9 ms | 3.2 MiB | 15.4 MiB |
| music.mkv | 25.4 ms | 59.7 ms | 21.3 ms | 64.3 ms | 3.2 MiB | 15.6 MiB |
| film-ac3.mkv | 31.4 ms | 56.3 ms | 25.8 ms | 59.0 ms | 2.8 MiB | 15.1 MiB |
| film-eac3.mp4 | 27.5 ms | 50.9 ms | 24.5 ms | 56.2 ms | 2.7 MiB | 15.9 MiB |
| book.m4a | 229 ms | 310 ms | 223 ms | 381 ms | 3.7 MiB | 22.3 MiB |

## Low-power x86-64, Linux, ffmpeg 9.1

Pieria's static musl build. GNU time gives CPU time in steps of 10 ms.

| File | Pieria | ffmpeg | Pieria CPU | ffmpeg CPU | Pieria peak | ffmpeg peak |
|---|---|---|---|---|---|---|
| music.m4a | 25.3 ms | 143 ms | 10 ms | 170 ms | 2.8 MiB | 54.4 MiB |
| music.mkv | 24.3 ms | 141 ms | 10 ms | 170 ms | 2.9 MiB | 53.9 MiB |
| film-ac3.mkv | 66.2 ms | 133 ms | 60 ms | 150 ms | 2.5 MiB | 53.3 MiB |
| film-eac3.mp4 | 32.4 ms | 142 ms | 20 ms | 160 ms | 2.4 MiB | 54.1 MiB |
| book.m4a | 303 ms | 583 ms | 260 ms | 790 ms | 3.1 MiB | 54.0 MiB |

## What it shows

- The job meets the speed rule on these files: faster and lighter in every row, on both machines.
- The closest is the hour-long book on the arm64 machine, 229 ms against 310 ms. It's 601
  segments, and after each one the list is written again whole, as ffmpeg also does.
- Memory stays flat however long a segment runs: segments are written as their bytes gather,
  64 KiB at a time. The whole hour-long book as one segment (`--starts 0`, 31 MB) peaked at
  3.2 MiB on the arm64 machine.
- Matroska blocks are held until the next frame is read, to place laced frames. On the x86-64
  machine that took the AC-3 file from 53.6 ms to 66 ms, in the same session against the
  previous build (median of 15 runs each), and `music.mkv` from 20.1 ms to 23.3 ms. The copy
  with video, which runs closer to ffmpeg's time, doesn't hold blocks for that reason
  (`docs/decisions/ts-audio-only.md`).
- The copy runs on one thread: reading audio ahead on a thread of its own, as the copy with
  video does, wasn't tried, as there was no gap to close.
