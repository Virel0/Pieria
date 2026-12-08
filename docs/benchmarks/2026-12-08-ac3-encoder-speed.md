# AC-3 and E-AC-3 encoding on one thread, 2026-12-08

`2026-12-07-matrix.md` found `pieria convert --threads 1` to AC-3 and E-AC-3 2.39 and 2.23 times
slower than ffmpeg with `-threads 1` on the low-power x86-64 machine, and 1.63 and 1.42 times on
the AVX-512 one. A profile of the conversion on one thread (stacks sampled every few
milliseconds) put the time in the encoder's bit allocation search, exponent planning,
transforms and bit writing, with no one place above a fifth. Four changes, all to how the
encoder counts, none to what it writes:

- **Counting mantissa bits** for each SNR offset tried: the four counts (bits of mantissas that
  stand alone, and how many of each grouped quantizer) now sit in 16-bit fields of one number,
  so each bin adds one table entry, looked up by its bit allocation address, instead of five
  steps.
- **Offsets tried twice:** filling an AC-3 frame searches for its SNR offset and then measures
  the frame at the offset found, and again for the 5/8 and 3/8 limits, each time counting every
  bin again; the last 16 offsets' counts are now kept for the frame.
- **The first CRC's leading word,** which divided by x once per bit of the frame's first 5/8,
  now divides by x^8 at a time through a 256-entry table.
- **Gathering samples:** integer samples became floats through a flattened `Option`, which
  copied them one at a time; extending from the iterator itself lets the copy know its length.

## Method

The matrix's file (`surround.flac`, 3 minutes of 48 kHz 16-bit 5.1), timed as the matrix times
the conversions: each command started through GNU time on Linux (`os.wait4` on the desktop), the
commands taking turns, 7 runs each, the first not counted; the median wall time, with the median
processor time in brackets, and the largest peak memory of the other six. "Main" is `pieria` at
`f7718db`, "new" this change, both built the same way: static `x86_64-unknown-linux-musl`,
release, no `target-cpu` for the two Linux machines, the native release build on the desktop.
The commands are the matrix's: `pieria convert [--threads 1] surround.flac OUT --to ac3 --bitrate
640 --format raw` and `--to eac3`, and ffmpeg with `-threads 1` before and after `-i`,
`-map 0:a:0 -vn -c:a ac3 -b:a 640k` and `-c:a eac3`. On the AVX-512 machine each row ran only while
the 1-minute load was under 1.0 and no other ffmpeg ran; the AC-3 row was run again because
another ffmpeg had started during its first run.

The output didn't change: on every run, main's and the new build's files were the same bytes, and
on the desktop 32 more conversions (the 5.1 file and a 44.1 kHz stereo one, to AC-3 and E-AC-3,
at 96, 192, 384 and 640 kbit/s, on 1 and 4 threads) gave the same bytes from both.

## Results

Low-power x86-64 (4 cores, SSE4.2), ffmpeg 9.1:

| | AC-3 | E-AC-3 | Peak memory |
|---|---|---|---|
| Pieria main, 1 thread | 3.11 s (3.10 s) | 2.75 s (2.73 s) | 5.4 MiB |
| Pieria new, 1 thread | 2.59 s (2.57 s) | 2.49 s (2.47 s) | 5.4 MiB |
| ffmpeg, `-threads 1` | 1.29 s (2.37 s) | 1.30 s (2.39 s) | 53.2, 55.3 MiB |
| Pieria main, default (4 threads) | 1.15 s (3.53 s) | 1.04 s (3.17 s) | 17.3, 17.2 MiB |
| Pieria new, default | 985 ms (3.03 s) | 952 ms (2.94 s) | 17.8, 17.4 MiB |

AVX-512 x86-64 (16 logical cores), ffmpeg 7.0.2:

| | AC-3 | E-AC-3 | Peak memory |
|---|---|---|---|
| Pieria main, 1 thread | 865 ms (840 ms) | 748 ms (720 ms) | 4.6 MiB |
| Pieria new, 1 thread | 728 ms (705 ms) | 696 ms (670 ms) | 4.6 MiB |
| ffmpeg, `-threads 1` | 529 ms (960 ms) | 525 ms (960 ms) | 15.4 MiB |
| Pieria main, default (4 threads) | 262 ms (960 ms) | 230 ms (845 ms) | 14.5, 14.3 MiB |
| Pieria new, default | 199 ms (845 ms) | 195 ms (830 ms) | 14.5 MiB |

arm64 desktop, ffmpeg 9.0.2 (its 1-minute load was about 4 from other processes; no builds
ran):

| | AC-3 | E-AC-3 | Peak memory |
|---|---|---|---|
| Pieria main, 1 thread | 872 ms (870 ms) | 762 ms (760 ms) | 5.1 MiB |
| Pieria new, 1 thread | 717 ms (715 ms) | 684 ms (682 ms) | 5.1 MiB |
| ffmpeg, `-threads 1` | 899 ms (1.59 s) | 842 ms (1.53 s) | 16.0, 16.1 MiB |
| Pieria main, default (4 threads) | 255 ms (1.01 s) | 224 ms (896 ms) | 16.0 MiB |
| Pieria new, default | 195 ms (849 ms) | 185 ms (818 ms) | 16.2, 16.3 MiB |

On one thread AC-3 takes 0.83 of main's wall time on the low-power machine, 0.84 on the AVX-512
one and 0.82 on the desktop; E-AC-3, whose frames skip the AC-3 limits and so the repeated
offsets, 0.90, 0.93 and 0.90. Against ffmpeg with `-threads 1` that leaves AC-3 at 2.00 and 1.38
of its wall time on the two x86-64 machines (from 2.41 and 1.64) and E-AC-3 at 1.91 and 1.33
(from 2.11 and 1.42); on the desktop Pieria was already faster and is now at 0.80 and 0.81.
Pieria's processor time on one thread is now 1.08 and 1.03 of ffmpeg's on the low-power machine
and below it on the other two: what is left of the gap there is ffmpeg running its decoding,
encoding and writing on separate threads even with `-threads 1`.
