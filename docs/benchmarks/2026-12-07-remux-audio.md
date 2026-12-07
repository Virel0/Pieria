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
| music.m4a | 28.5 ms | 55.7 ms | 21.2 ms | 58.7 ms | 3.6 MiB | 15.6 MiB |
| music.mkv | 22.8 ms | 51.1 ms | 17.7 ms | 57.3 ms | 3.6 MiB | 15.0 MiB |
| film-ac3.mkv | 26.2 ms | 49.8 ms | 18.7 ms | 52.3 ms | 3.5 MiB | 15.0 MiB |
| film-eac3.mp4 | 28.0 ms | 47.8 ms | 22.1 ms | 54.3 ms | 3.7 MiB | 15.3 MiB |
| book.m4a | 236 ms | 310 ms | 231 ms | 382 ms | 3.8 MiB | 22.2 MiB |

## Low-power x86-64, Linux, ffmpeg 9.1

Pieria's static musl build. GNU time gives CPU time in steps of 10 ms.

| File | Pieria | ffmpeg | Pieria CPU | ffmpeg CPU | Pieria peak | ffmpeg peak |
|---|---|---|---|---|---|---|
| music.m4a | 26.0 ms | 173 ms | 20 ms | 180 ms | 3.2 MiB | 54.5 MiB |
| music.mkv | 23.8 ms | 212 ms | 10 ms | 190 ms | 3.2 MiB | 53.9 MiB |
| film-ac3.mkv | 37.6 ms | 165 ms | 30 ms | 170 ms | 3.1 MiB | 53.3 MiB |
| film-eac3.mp4 | 30.3 ms | 142 ms | 20 ms | 160 ms | 3.4 MiB | 54.0 MiB |
| book.m4a | 317 ms | 606 ms | 270 ms | 810 ms | 3.1 MiB | 54.1 MiB |

## What it shows

- The job meets the speed rule on these files: faster and lighter in every row, on both machines.
- The closest is the hour-long book on the arm64 machine, 236 ms against 310 ms. It's 601
  segments, and after each one the list is written again whole, as ffmpeg also does.
- The copy runs on one thread: reading audio ahead on a thread of its own, as the copy with
  video does, wasn't tried, as there was no gap to close.
