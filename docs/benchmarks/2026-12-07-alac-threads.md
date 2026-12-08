# ALAC decoding on several threads, 2026-12-07

`2026-12-07-matrix.md` found ALAC decoding 2.00 and 4.57 times slower than ffmpeg at both tools'
defaults, on the low-power and the AVX-512 x86-64 machines, though faster on one thread each:
`pieria-alac` had no threaded path, while ffmpeg decodes several frames at once. Its new
`decode_threaded` reads frames on one thread and decodes runs of 8 on worker threads, and the
`decode` example uses it, on as many threads as `Threads::default` gives (the processor's cores,
at most 4), or `threads N`.

## Method

The matrix's file (`alac.m4a`, 5 minutes of 44.1 kHz 16-bit stereo, ffmpeg's `alac` encoder),
binaries and machines, timed as the matrix times them: each command started through GNU time,
the commands taking turns, 7 runs each, the first not counted; the median wall time, with the
median processor time in brackets, and the largest peak memory of the other six. "Main" is the
example at `06d1013`, built the same way (static `x86_64-unknown-linux-musl`, release, no
`target-cpu`). ffmpeg ran as `ffmpeg -i alac.m4a -f s32le -`, with `-threads 1` before `-i` for
one thread. Before timing, main's output, the new example's at its default and with `threads 1`
were compared: all three are the same bytes (SHA-256) on both machines.

## Results

Low-power x86-64 (4 cores, SSE4.2), ffmpeg 9.1:

| | Wall time (processor time) | Peak memory |
|---|---|---|
| Pieria, main | 1.22 s (1.21 s) | 1.7 MiB |
| Pieria, default (4 threads) | 325 ms (1.27 s) | 5.3 MiB |
| Pieria, `threads 1` | 1.22 s (1.21 s) | 1.8 MiB |
| ffmpeg, default | 509 ms (1.46 s) | 52.7 MiB |
| ffmpeg, `-threads 1` | 1.30 s (1.41 s) | 51.9 MiB |

AVX-512 x86-64 (16 logical cores), ffmpeg 7.0.2, run only while its 1-minute load was under 1.0
and no other ffmpeg ran:

| | Wall time (processor time) | Peak memory |
|---|---|---|
| Pieria, main | 306 ms (300 ms) | 1.6 MiB |
| Pieria, default (4 threads) | 76 ms (310 ms) | 4.6 MiB |
| Pieria, `threads 1` | 307 ms (300 ms) | 1.8 MiB |
| ffmpeg, default | 67 ms (650 ms) | 18.1 MiB |
| ffmpeg, `-threads 1` | 424 ms (450 ms) | 13.9 MiB |

At the defaults Pieria now takes 0.64 of ffmpeg's wall time on the low-power machine, where it
took 2.00. On the AVX-512 machine it is 4.0 times as fast as before but still 1.14 times ffmpeg's
wall time: ffmpeg decodes on all 16 cores there (650 ms of processor time), Pieria on 4, the most
`Threads::default` gives (`docs/decisions/threads.md`), with under half of ffmpeg's processor
time. Four threads would need a decoder 1.14 times as fast on one thread to draw level there.
