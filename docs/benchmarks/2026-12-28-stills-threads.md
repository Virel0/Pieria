# Threads for previews and credits, 2026-12-28

Previews of H.264 decoded on the processor take 3 threads, and the credits search 11. Both then need less
memory than ffmpeg on every machine and file here, and are at least 1.5 times as fast as it. MPEG-2 takes up
to 8 threads where the system doesn't say how many processors are free, and is then faster than ffmpeg there.

## Method

`trickplay --width 320 --interval 10` and `black-frames --start 0 --length 30`, with `--api cpu` and
`--threads N`, on 30 seconds of film in 1920x818 and on the same film repeated to 600 seconds. ffmpeg:
`-skip_frame nokey` with `fps=1/10`, `scale` and `tile`; `-t 30` with `blackframe`. Three runs each (five on
the 4-core machine): the shortest wall time and the largest peak resident memory. aarch64: 16 processors,
idle. x86-64: 4 cores, SSE4.2 at most, idle.

## Previews

| Threads | aarch64, 10 bits, 30 s | 10 bits, 600 s | 8 bits, 30 s | x86-64, 10 bits, 30 s | 8 bits, 30 s |
|---|---|---|---|---|---|
| 1 | 0.11 s, 38 MB | 1.90 s, 47 MB | 0.11 s, 29 MB | | |
| 2 | 0.06 s, 51 MB | 0.88 s, 65 MB | 0.06 s, 38 MB | 0.18 s, 52 MB | 0.17 s, 39 MB |
| **3** | 0.05 s, 61 MB | 0.61 s, 71 MB | 0.05 s, 46 MB | 0.15 s, 64 MB | 0.15 s, 46 MB |
| 4 | 0.05 s, 79 MB | 0.51 s, 83 MB | 0.04 s, 51 MB | 0.15 s, 71 MB | 0.13 s, 51 MB |
| 5 | | | | 0.15 s, 79 MB | 0.13 s, 58 MB |
| 8 | 0.04 s, 112 MB | 0.40 s, 115 MB | 0.04 s, 66 MB | | |
| 16 | 0.05 s, 123 MB | 0.38 s, 175 MB | 0.04 s, 74 MB | | |
| ffmpeg | 0.12 s, 83 MB | 1.86 s, 89 MB | 0.12 s, 72 MB | 0.27 s, 100 MB | 0.26 s, 90 MB |

## Credits, 30 seconds, aarch64

| Threads | 10 bits | 8 bits |
|---|---|---|
| 4 | 0.43 s, 76 MB | 0.37 s, 52 MB |
| 8 | 0.25 s, 117 MB | 0.22 s, 80 MB |
| **11** | 0.21 s, 150 MB | 0.18 s, 97 MB |
| 16 | 0.18 s, 190 MB | 0.16 s, 123 MB |
| ffmpeg | 0.39 s, 179 MB | 0.28 s, 124 MB |

Each thread decodes a picture of its own, 4.7 MB in 10 bits, beside the pictures held for their turn.

## MPEG-2 credits, 30 seconds of 1080p, aarch64

That system has no `/proc`, so `Threads::free` gave 4. Best of four runs:

| Threads | Time | Processor time | Memory |
|---|---|---|---|
| 4 | 0.14 s | 0.51 s | 27 MB |
| 6 | 0.12 s | 0.53 s | 26 MB |
| **8** | 0.11 s | 0.54 s | 26 MB |
| 10 | 0.10 s | 0.55 s | 27 MB |
| 16 | 0.10 s | 0.60 s | 27 MB |
| ffmpeg | 0.15 s | 1.15 s | 35 MB |

`bench/compare.py` gives 0.113 s against 0.145, where it gave 1.03 times ffmpeg's time before. The MPEG-2
transcode to 720 lines, 1.08 times in the first whole comparison, takes 0.86 to 0.90 times ffmpeg's now, with
4 threads as with 8.
