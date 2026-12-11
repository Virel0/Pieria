# Release builds with link-time optimization, 2026-12-10

`2026-12-10-mpeg2-speed.md` found the MPEG-2 decoder about 6 % faster on one thread when built
with link-time optimization across crates and one code unit. This measures that change to the
workspace's release profile (`lto = "fat"`, `codegen-units = 1`) against main as it was
(`04ceaa8`, Cargo's defaults), for MPEG-2 decoding and three other jobs, on both machines.

## Method

The `pieria` command, built both ways with `cargo build --release --locked`; on x86-64 a static
`x86_64-unknown-linux-musl` build of each, made on the aarch64 machine and copied over.

- **MPEG-2:** `pieria decode IN -o /dev/null --threads N` on the 1080i and 576i streams of
  `2026-12-10-mpeg2-decode.md`, on one thread and on every core; ffmpeg as there,
  `ffmpeg -i IN -f rawvideo -y /dev/null`, with `-threads 1` before `-i` for one thread.
- **AAC and MP3 encoding:** `pieria convert --threads 1 IN OUT --to aac` and `--to mp3`, from a
  3-minute 48 kHz stereo WAV file of pink noise with a 440 Hz tone, made by ffmpeg's
  `anoisesrc` and `sine` (34.6 MB).
- **FLAC decoding and loudness:** `pieria loudness --threads 1` on the same audio as FLAC
  (24.0 MB).

The commands took turns, 11 runs each, the first not counted: the median wall time, the median
processor time in brackets, and the largest peak memory of the other ten.

- Desktop-class aarch64, 16 cores, ffmpeg 9.0.2. Other work kept its 1-minute load average at
  19 to 31 during the runs, so the all-cores times are the least steady.
- Low-power x86-64, 4 cores, ffmpeg 9.1, its load 0.5 before the runs.

## Results

Desktop-class aarch64:

| | Before | After |
|---|---|---|
| MPEG-2 1080i, 1 thread | 465 ms (463 ms), 34.7 MiB | 439 ms (438 ms), 34.7 MiB |
| MPEG-2 1080i, 16 threads | 111 ms (726 ms), 38.1 MiB | 110 ms (701 ms), 37.7 MiB |
| MPEG-2 576i, 1 thread | 302 ms (300 ms), 23.8 MiB | 291 ms (289 ms), 23.8 MiB |
| MPEG-2 576i, 16 threads | 100 ms (561 ms), 25.3 MiB | 96 ms (554 ms), 25.4 MiB |
| AAC encoding | 575 ms (570 ms), 6.6 MiB | 579 ms (576 ms), 6.4 MiB |
| MP3 encoding | 789 ms (784 ms), 5.6 MiB | 784 ms (782 ms), 5.6 MiB |
| FLAC loudness | 320 ms (318 ms), 4.1 MiB | 317 ms (316 ms), 4.0 MiB |

ffmpeg on the same runs: 1080i 418 ms (481 ms) on `-threads 1` and 112 ms (561 ms) by default;
576i 272 ms (314 ms) and 93 ms (427 ms).

Low-power x86-64:

| | Before | After |
|---|---|---|
| MPEG-2 1080i, 1 thread | 1,757 ms (1,748 ms), 33.2 MiB | 1,695 ms (1,686 ms), 32.8 MiB |
| MPEG-2 1080i, 4 threads | 763 ms (2,184 ms), 36.0 MiB | 743 ms (2,111 ms), 35.8 MiB |
| MPEG-2 576i, 1 thread | 964 ms (960 ms), 22.3 MiB | 933 ms (929 ms), 21.9 MiB |
| MPEG-2 576i, 4 threads | 406 ms (1,192 ms), 24.5 MiB | 391 ms (1,154 ms), 24.2 MiB |
| AAC encoding | 3,022 ms (3,007 ms), 14.1 MiB | 2,993 ms (2,976 ms), 14.1 MiB |
| MP3 encoding | 2,984 ms (2,972 ms), 14.1 MiB | 2,978 ms (2,958 ms), 14.1 MiB |
| FLAC loudness | 833 ms (831 ms), 14.1 MiB | 835 ms (833 ms), 14.2 MiB |

ffmpeg on the same runs: 1080i 1,141 ms (1,719 ms) on `-threads 1` and 676 ms (1,958 ms) by
default; 576i 651 ms (862 ms) and 370 ms (931 ms).

MPEG-2 on one thread takes 3 % to 6 % less time on both machines. The other three jobs move by
1 % or less either way, within the spread of these runs. A second run on aarch64, 21 runs each
under a load of 15 to 21, gave the same picture on one thread: 1080i 538 to 510 ms, 576i 331 to
316 ms, the other jobs from 1 % slower to 3 % faster.

Against ffmpeg's `-threads 1`, Pieria on one thread now takes 1.05 (1080i) and 1.07 (576i) times
its wall time on aarch64, and 1.49 and 1.43 times on x86-64. In processor time it uses less than
ffmpeg for 1080i on both machines and for 576i on aarch64, and 8 % more for 576i on x86-64.

## Same output

Every output hashes the same before and after, on both machines: the frames of the 1080i and
576i streams and of the crate's 8 test streams, each on one thread and on every core; the AAC
and MP3 files; and the loudness report. The hashes also match between the two machines.

## Build time and size

A full `cargo build --release --locked` from an empty target folder on the aarch64 machine took
11.9 s before and 53.7 s after, and the x86-64 musl build 12.2 s and 60.1 s, both under the load
above. The `pieria` binary went from 7.4 MB to 5.9 MB on aarch64 and from 9.6 MB to 8.0 MB on
x86-64.
