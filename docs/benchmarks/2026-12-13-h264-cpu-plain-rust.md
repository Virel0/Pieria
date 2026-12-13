# H.264 decoding on the processor in plain Rust, 2026-12-13

The first speed step for `pieria-h264` (`docs/decisions/h264-cpu-decoder.md`): its hot loops
rewritten in plain Rust, no threads and no vector code of its own yet. Compared with the first
part (`2026-12-13-h264-cpu-decode.md`) and with ffmpeg, as the speed rule asks
(`docs/decisions/speed-and-memory.md`): wall time, processor time and peak memory.

## Method

Three streams made by x264 through ffmpeg from `testsrc2` with noise added
(`noise=alls=8:allf=t`), 240 frames at 24 frames a second, `-preset medium -crf 23`:

- 720p Main CAVLC: 1280 × 720, `-profile:v main -coder 0`, B-frames, 8.3 MB.
- 1080p High: 1920 × 1080, CABAC, B-frames, 8x8 transforms, 25.9 MB.
- 2160p High: 3840 × 2160, as 1080p, 111.2 MB.

Pieria ran as `pieria decode IN -o /dev/null` (release build), ffmpeg as
`ffmpeg -threads 1 -i IN -f rawvideo -pix_fmt yuv420p -y /dev/null`, and without `-threads 1`.
Each command ran in turn, five times for 720p and 1080p and three for 2160p, the first not
counted: the median wall time and processor time, and the largest peak memory of the rest.
Before timing, each stream's frames were checked equal byte for byte with ffmpeg's decoder
running its C code alone (`-cpuflags 0`), on both machines.

- aarch64, 16 cores, ffmpeg 9.0.2. Other work kept its load average between 5 and 20, so its
  times vary by up to a tenth from run to run.
- x86-64, a 4-core low-power processor without AVX, ffmpeg 9.1, otherwise idle. Pieria's build
  for it uses SSE2 alone (musl, statically linked).

## Results

aarch64:

| | 720p Main CAVLC | 1080p High | 2160p High |
|---|---|---|---|
| Pieria before | 2,300 ms (2,298 ms), 20.8 MiB | 7,271 ms (7,267 ms), 37.4 MiB | |
| Pieria now | 1,133 ms (1,131 ms), 20.6 MiB | 4,374 ms (4,372 ms), 38.0 MiB | 19,004 ms (18,991 ms), 127.5 MiB |
| ffmpeg, `-threads 1` | 473 ms (501 ms), 41.0 MiB | 2,473 ms (2,532 ms), 62.7 MiB | 10,642 ms (10,841 ms), 172.5 MiB |
| ffmpeg, default | 86 ms (627 ms), 109.4 MiB | 321 ms (2,913 ms), 174.3 MiB | 1,110 ms (12,434 ms), 579.3 MiB |

x86-64:

| | 720p Main CAVLC | 1080p High | 2160p High |
|---|---|---|---|
| Pieria before | 7,834 ms (7,806 ms), 19.3 MiB | 21,878 ms (21,791 ms), 36.9 MiB | |
| Pieria now | 4,587 ms (4,567 ms), 19.7 MiB | 14,801 ms (14,738 ms), 36.6 MiB | 62,052 ms (61,801 ms), 128.3 MiB |
| ffmpeg, `-threads 1` | 1,281 ms (1,519 ms), 76.0 MiB | 4,875 ms (5,373 ms), 95.9 MiB | 19,757 ms (21,856 ms), 210.7 MiB |
| ffmpeg, default | 535 ms (1,728 ms), 100.2 MiB | 1,646 ms (5,816 ms), 158.3 MiB | 6,332 ms (23,493 ms), 404.6 MiB |

Wall time, with processor time in brackets, and peak memory. "Before" is the first part (main
at 9116380), timed in the same session.

The plain-Rust changes take 1.7 to 2.0 times less time on aarch64 and 1.5 to 1.7 times less on
x86-64, with the same peak memory. Pieria still takes 1.8 to 2.4 times ffmpeg's
single-threaded time on aarch64 and 2.9 to 3.6 times on x86-64, where ffmpeg's vector code
does more of the work. The speed rule isn't met yet; threads and vector code come next.

A sample of the 1080p decode on aarch64 now spends about 30 % of its time decoding residual
blocks' CABAC bins (271 million context-coded bins, about 5 ns each), about a quarter in the
deblocking filter, and less than a tenth in interpolation; the 720p CAVLC decode spends about
a third in the deblocking filter.
