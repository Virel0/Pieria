# WavPack decoding on several threads, 2026-12-07

`2026-12-07-matrix.md` found WavPack decoding 1.66 and 5.55 times slower than ffmpeg at both
tools' defaults, on the low-power and the AVX-512 x86-64 machines, though faster on one thread
each: `pieria-wavpack`'s `decode` example decoded on one thread while ffmpeg decodes several
frames at once. The example now takes `threads N` and, without it, decodes a WavPack file's
frames on as many threads as `Threads::default` gives (the processor's cores, at most 4), through
`each_frame_threaded`, which `pieria-audio` already used.

## Method

The matrix's file (`wv.wv`, 5 minutes of 44.1 kHz 16-bit stereo, ffmpeg's `wavpack` encoder),
binaries and machines, timed as the matrix times them: each command started through GNU time,
the commands taking turns, 7 runs each, the first not counted; the median wall time, with the
median processor time in brackets, and the largest peak memory of the other six. "Main" is the
example at `06d1013`, built the same way (static `x86_64-unknown-linux-musl`, release, no
`target-cpu`). ffmpeg ran as `ffmpeg -i wv.wv -f s32le -`, with `-threads 1` before `-i` for
one thread. Before timing, main's output, the new example's at its default and with `threads 1`
were compared: all three are the same bytes (SHA-256) on both machines.

## Results

Low-power x86-64 (4 cores, SSE4.2), ffmpeg 9.1:

| | Wall time (processor time) | Peak memory |
|---|---|---|
| Pieria, main | 886 ms (870 ms) | 1.6 MiB |
| Pieria, default (4 threads) | 260 ms (1.00 s) | 5.0 MiB |
| Pieria, `threads 1` | 913 ms (895 ms) | 1.8 MiB |
| ffmpeg, default | 460 ms (1.27 s) | 52.6 MiB |
| ffmpeg, `-threads 1` | 1.10 s (1.21 s) | 51.8 MiB |

AVX-512 x86-64 (16 logical cores), ffmpeg 7.0.2, run only while its 1-minute load was under 1.0
and no other ffmpeg ran:

| | Wall time (processor time) | Peak memory |
|---|---|---|
| Pieria, main | 333 ms (325 ms) | 1.6 MiB |
| Pieria, default (4 threads) | 87 ms (370 ms) | 4.3 MiB |
| Pieria, `threads 1` | 329 ms (320 ms) | 1.8 MiB |
| ffmpeg, default | 60 ms (590 ms) | 16.5 MiB |
| ffmpeg, `-threads 1` | 366 ms (390 ms) | 13.8 MiB |

At the defaults Pieria now takes 0.57 of ffmpeg's wall time on the low-power machine, where it
took 1.66. On the AVX-512 machine it is 3.8 times as fast as before but still 1.46 times
ffmpeg's wall time: ffmpeg decodes on all 16 cores there (590 ms of processor time), Pieria on 4,
the most `Threads::default` gives (`docs/decisions/threads.md`), with 63 % of ffmpeg's processor
time. Four threads would need a decoder 1.46 times as fast on one thread to draw level there.
