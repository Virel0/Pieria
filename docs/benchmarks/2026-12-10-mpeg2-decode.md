# MPEG-2 video decoding, 2026-12-10

`pieria-mpeg2` against ffmpeg's MPEG-2 decoder, as the speed rule asks
(`docs/decisions/speed-and-memory.md`): wall time, processor time and peak memory, on one thread
and on all of them, and how far the frames differ.

## Method

Two streams made with ffmpeg's `mpeg2video` encoder from `testsrc2` with noise added
(`noise=alls=12:allf=t` and `alls=8`), interlaced (`setfield=tff`, `-flags +ilme+ildct`), groups
of 12 with two B-frames:

- 1080i: 1920 × 1080, 250 frames, 15 Mbit/s, 18.8 MB.
- 576i: 720 × 576, 500 frames, 6 Mbit/s, 15.0 MB.

Pieria decoded each with a small program that calls `decode_threaded` and writes every frame's
planes to `/dev/null`, reading the stream a mebibyte at a time, the same work as
`pieria decode IN -o /dev/null`; on the desktop machine both were timed and agree within 2 %.
ffmpeg ran as `ffmpeg -i IN -f rawvideo -y /dev/null`, with `-threads 1` before `-i` for one
thread. Each command ran 7 times in turn, the first not counted: the median wall time, with the
median processor time in brackets, and the largest peak memory of the other six.

- Desktop-class aarch64, 16 cores, ffmpeg 9.0.2; Pieria on 16 threads.
- Low-power x86-64, 4 cores, SSE4.2, ffmpeg 9.1, with its load under 0.1; Pieria a static
  `x86_64-unknown-linux-musl` build, on 4 threads.

## Results

Desktop-class aarch64:

| | 1080i | 576i |
|---|---|---|
| Pieria, 1 thread | 706 ms (705 ms), 34.2 MiB | 456 ms (455 ms), 23.2 MiB |
| Pieria, 16 threads | 128 ms (1,023 ms), 36.7 MiB | 113 ms (740 ms), 24.7 MiB |
| ffmpeg, `-threads 1` | 383 ms (436 ms), 44.7 MiB | 259 ms (294 ms), 24.2 MiB |
| ffmpeg, default | 104 ms (553 ms), 48.6 MiB | 91 ms (425 ms), 25.0 MiB |

Low-power x86-64:

| | 1080i | 576i |
|---|---|---|
| Pieria, 1 thread | 3,836 ms (3,817 ms), 31.6 MiB | 2,260 ms (2,252 ms), 20.1 MiB |
| Pieria, 4 threads | 1,324 ms (4,292 ms), 31.9 MiB | 793 ms (2,553 ms), 20.6 MiB |
| ffmpeg, `-threads 1` | 1,141 ms (1,719 ms), 81.3 MiB | 652 ms (864 ms), 62.5 MiB |
| ffmpeg, default | 676 ms (1,949 ms), 107.5 MiB | 372 ms (938 ms), 62.2 MiB |

Pieria doesn't meet the speed rule yet. On one thread it takes 1.84 (1080i) and 1.76 (576i)
times ffmpeg's wall time on the desktop machine, and 3.36 and 3.47 times on the low-power one;
on all threads 1.23 and 1.24 times, and 1.96 and 2.13 times. It holds less memory than ffmpeg
in every case. ffmpeg has inverse DCTs for particular processors (its `-idct` option lists NEON
and MMX ones); Pieria's code is plain Rust, and its inverse DCT computes the exact transform
rather than an approximation (`docs/decisions/mpeg2-idct.md`). On the desktop machine, fused
multiply-add in that transform made one thread 10 % faster (1080i) and 9 % (576i), with the same
output; it waits on the decision `simd.md` would need. Vector code under `docs/decisions/simd.md`,
timed on the low-power machine, is the next step. `2026-12-10-mpeg2-speed.md` records that step and
its numbers.

## How far the frames differ

Every frame compared sample by sample with ffmpeg's, all three planes:

| | Frames equal | Samples that differ | Largest difference | PSNR |
|---|---|---|---|---|
| 1080i, ffmpeg's default inverse DCT | 0 of 250 | 0.79 % | 3 | 69.16 dB |
| 1080i, ffmpeg `-idct faani` | 37 of 250 | 847 | 1 | 107.76 dB |
| 576i, ffmpeg's default inverse DCT | 0 of 500 | 1.25 % | 3 | 67.14 dB |
| 576i, ffmpeg `-idct faani` | 208 of 500 | 540 | 1 | 105.74 dB |

ffmpeg's default transform is an integer approximation. Its floating-point one (`faani`) agrees
with the exact transform but for a few samples, which P- and B-frames carry on: at the first of
them in the 1080i stream's first frame, the exact transform gives 47.4999998, which Pieria
rounds to 47 and ffmpeg to 48. Pieria's output was the same bytes on 1, 2, 4, 8 and
16 threads.
