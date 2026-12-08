# FLAC files decoded on several threads in jobs, 2026-12-07

`2026-12-07-matrix.md` found `pieria silence` on a FLAC file 1.76 times slower than ffmpeg's
`silencedetect` at both tools' defaults on the AVX-512 x86-64 machine: `pieria-audio` decoded
native FLAC files on one thread, beside the job, while ffmpeg decodes several FLAC frames at
once. `pieria-audio` now decodes them through `pieria_flac::each_block_threaded` on the job's
threads, as it already did WavPack files and FLAC in Ogg. Every job reading a native FLAC file
goes through it, so loudness and conversion were timed too.

## Method

The matrix's file (`cd.flac`, 5 minutes of 44.1 kHz 16-bit stereo, ffmpeg's encoder at
`-compression_level 8`), binaries and machines, timed as the matrix times them: each command
started through GNU time, the commands taking turns, 7 runs each, the first not counted; the
median wall time, with the median processor time in brackets, and the largest peak memory of
the other six. "Main" is `pieria` at `06d1013`, built the same way (static
`x86_64-unknown-linux-musl`, release, no `target-cpu`); "default" is 4 threads on both machines.
ffmpeg ran the matrix's commands. On both machines, main and this change printed the same
silences and loudness, and wrote the same ALAC file, byte for byte.

## Silence

| Machine | Main, default | Default | Main, `--threads 1` | `--threads 1` | ffmpeg, default | ffmpeg, one thread |
|---|---|---|---|---|---|---|
| Low-power x86-64, 4 cores | 331 ms (350 ms) | 132 ms (455 ms) | 342 ms (330 ms) | 342 ms (330 ms) | 298 ms (800 ms) | 523 ms (770 ms) |
| AVX-512 x86-64, 16 cores | 87 ms (90 ms) | 24 ms (110 ms) | 90 ms (80 ms) | 87 ms (80 ms) | 48 ms (365 ms) | 159 ms (240 ms) |

Peak memory at the default rose from 7.2 to 12.8 MiB and from 4.6 to 8.6 MiB; ffmpeg's was 52.2
and 16.3 MiB. Against ffmpeg at the defaults, silence on FLAC takes 0.44 and 0.50 of its wall
time, where it took 1.11 and 1.81 in this run's main.

## Loudness and conversion to ALAC

| Machine | Row | Main, default | Default | Peak, main / this |
|---|---|---|---|---|
| Low-power | `pieria loudness` | 1.17 s (1.49 s) | 1.05 s (1.46 s) | 10.8 / 14.9 MiB |
| Low-power | `pieria convert --to alac` | 1.05 s (2.90 s) | 1.05 s (3.03 s) | 12.1 / 17.6 MiB |
| AVX-512 | `pieria loudness` | 322 ms (400 ms) | 317 ms (460 ms) | 8.5 / 12.3 MiB |
| AVX-512 | `pieria convert --to alac` | 223 ms (885 ms) | 237 ms (945 ms) | 9.4 / 14.1 MiB |

Loudness gains a little: its measurement, on the calling thread, takes most of its time.
Conversion to ALAC gains nothing, its encoder being the slowest stage, and on the AVX-512 machine
is 4 % slower (223 against 233 ms in a second run of 15 turns), with the decoder's four workers
beside the encoder's four; ffmpeg took 541 ms there and 1.71 s on the low-power machine, so
conversion stays well ahead of it. With `--threads 1` nothing changes.
