# VP8 on the processor, 2026-12-29

On a low-power x86-64 processor, with each program's default threads, `pieria-vp8` decodes HD video in
the time ffmpeg takes and about a third of its memory or less. On one thread it takes 1.27 times
ffmpeg's wall time, so the speed half of `docs/decisions/speed-and-memory.md` isn't met there. The
commands that decode VP8 take 0.67 to 0.89 of ffmpeg's time.

## Method

30 seconds (720 frames) at 1920x818 in WebM, encoded by ffmpeg's `libvpx` at 4.8 Mbit/s with alternate
frames and a key frame at most every 300, with Vorbis sound. Each command took turns with ffmpeg's,
three runs; the tables give the shortest wall time and its run's peak resident memory. The machine has
four cores, SSE4.2 and no AVX, had a load under 1.0, and ran ffmpeg 9.1. glibc builds. Both decoders hand
every frame on: ffmpeg's command is `-f rawvideo /dev/null`, as `-f null` copies nothing.

## The decoder on x86-64

| | Pieria | ffmpeg |
|---|---|---|
| Default threads (Pieria 5) | 1.62 s, 29 MB | 1.60 s, 109 MB or more |
| 1 thread | 5.66 s, 14 MB | 4.47 s, 71 MB |

ffmpeg's `-threads 1` limits its decoder alone: its other threads still read and write. In processor time
the two are level there, 5.62 s and 5.55 s. Six to eight threads gained Pieria nothing.

## What helped on x86-64

Wall time on one thread and on five, each step on top of the one before:

| | 1 thread | 5 threads |
|---|---|---|
| Start | 6.20 s | 1.89 s |
| The bool decoder branches and shifts by a table, since counting leading zeros is slow there | 5.94 s | 1.67 s |
| Interpolation keeps six rows at hand rather than a block of them, and does both chroma planes at once | 5.75 s | 1.64 s |
| Second-order blocks of one coefficient skip the transform; frames written out in one pass | 5.73 s | 1.63 s |
| Rows of the reference frame fetched ahead | 5.66 s | 1.62 s |

Tried and left out, as neither gained: tables that hold the range less one, and a bool decoder without
branches.

## In the commands

The same file and machine, all four cores. ffmpeg's commands: `libx264 -preset veryfast` at the same
bitrate with `scale`, `aac` and `hls`; `-skip_frame nokey` with `fps`, `scale` and `tile`; `fps=1`, `scale`
and `blackframe`.

| | Pieria | ffmpeg |
|---|---|---|
| `gpu-decode --api cpu` | 1.61 s, 37 MB | 1.61 s, 115 MB |
| `transcode` to 720 lines of H.264 on the processor at 3 Mbit/s, with AAC, in five segments | 9.67 s, 117 MB | 10.89 s, 289 MB |
| `trickplay` every 10 s | 0.10 s, 26 MB | 0.15 s, 68 MB |
| `black-frames` | 1.13 s, 33 MB | 1.27 s, 81 MB |

The two H.264 encoders' picture quality wasn't compared again here.
