# ALAC decoded on several threads in jobs, 2026-12-08

`pieria-alac` gained `decode_threaded` in #179, but `pieria-audio`, which every job decodes
through, still decoded ALAC in MP4 and Matroska on one thread, so `pieria silence` on an ALAC
file ran at the speed of one core while ffmpeg decodes several ALAC frames at once. ALAC from
MP4 and Matroska now goes through `decode_threaded` on the job's threads, as #178 did for native
FLAC: the container is read on a thread of its own, the frames decode on worker threads, and
the calling thread sends each block on in order with the cut the container gives it (an MP4
edit's end, a Matroska block's discard padding). With one thread nothing changes.

## Method

The matrix's `alac.m4a` (5 minutes of 44.1 kHz 16-bit stereo, ffmpeg's `alac` encoder), timed
as `2026-12-07-matrix.md` times jobs: each command started through GNU time, the commands
taking turns, 7 runs each, the first not counted; the median wall time, with the median
processor time in brackets, and the largest peak memory of the other six. "Main" is `pieria`
at `59d7354`, built the same way (static `x86_64-unknown-linux-musl`, release, no
`target-cpu`); "default" is 4 threads on both machines. ffmpeg ran the matrix's commands at its
default threads; on the low-power machine through a link of another name, since a service there
lowers the priority of processes named `ffmpeg`. The AVX-512 machine's rows ran when its
1-minute load was under 1.0 with no other ffmpeg running.

On both machines, main and this change printed the same silences and loudness and wrote the
same ALAC file, byte for byte.

| Machine | Job | Main, default | Default | Main, `--threads 1` | `--threads 1` | ffmpeg, default |
|---|---|---|---|---|---|---|
| Low-power x86-64, 4 cores | `silence` | 1.21 s (1.23 s) | 333 ms (1.29 s) | 1.23 s (1.21 s) | 1.23 s (1.21 s) | 550 ms (1.60 s) |
| Low-power x86-64 | `loudness` | 1.23 s (2.23 s) | 1.16 s (2.47 s) | 2.24 s (2.22 s) | 2.23 s (2.21 s) | 12.96 s (14.59 s) |
| Low-power x86-64 | `convert --to alac` | 1.31 s (3.60 s) | 1.16 s (3.69 s) | 3.42 s (3.40 s) | 3.42 s (3.39 s) | 1.71 s (3.04 s) |
| AVX-512 x86-64, 16 cores | `silence` | 301 ms (300 ms) | 78 ms (320 ms) | 304 ms (290 ms) | 305 ms (300 ms) | 74 ms (670 ms) |
| AVX-512 x86-64 | `loudness` | 337 ms (635 ms) | 355 ms (680 ms) | 616 ms (610 ms) | 616 ms (610 ms) | 3.49 s (4.22 s) |
| AVX-512 x86-64 | `convert --to alac` | 313 ms (790 ms) | 165 ms (900 ms) | 771 ms (760 ms) | 771 ms (760 ms) | 548 ms (1.06 s) |

Peak memory at the default rose from 6.7 to 11.3 MiB (silence), 7.6 to 14.2 MiB (loudness) and
11.0 to 16.4 MiB (conversion) on the low-power machine, and from 3.5 to 6.6, 6.4 to 11.1 and
6.1 to 13.2 MiB on the AVX-512 one; ffmpeg's was 17 to 95 MiB.

Silence on ALAC was 2.21 and 4.07 times ffmpeg's wall time at both tools' defaults; it is now
0.61 and 1.05, the remaining gap on the 16-core machine being Pieria's cap of 4 threads against
ffmpeg's 16. Conversion gains from 1.31 to 1.16 s and from 313 to 165 ms.

Loudness is the exception on the AVX-512 machine: its measurement, on the calling thread, sets
its pace, and the decoder's workers beside it cost 20 ms there (355 against 337 ms; a second
run of 16 turns gave 347 against 327 ms). On the low-power machine it gains 70 ms. Either way it
stays about a tenth of ffmpeg's time.
