# Remux with Dolby Vision 7 to 8.1, 2026-12-06

`pieria remux --dolby-vision-81` timed against the same copy with `--dolby-vision`, which keeps
the record and changes no frame. ffmpeg has no such conversion, so there is nothing of its to
time. The file is a public 1080p HEVC Main 10 test video of 30 s at 60 fps (1,797 frames,
48.2 MB) made into profile 7: `crates/pieria-remux/examples/dolby_vision_p7.rs` gave each frame
a profile 7 RPU with a residual and an enhancement layer NAL unit, and a profile 7 record. Each
command copied all 30 segments with `--offset-ms 10000`, run 21 times (31 on the arm64 machine)
alternating with the other, from a warm cache; the tables give the median wall and CPU time and
the largest peak memory.

| Machine | `--dolby-vision` wall | CPU | peak | `--dolby-vision-81` wall | CPU | peak |
|---|---|---|---|---|---|---|
| low-power x86-64, Linux | 47.7 ms | 83.6 ms | 13.1 MiB | 83.7 ms | 114.1 ms | 17.6 MiB |
| arm64 | 32.9 ms | 35.0 ms | 21.9 MiB | 46.3 ms | 44.6 ms | 26.4 MiB |

The rewrite costs about 20 µs of wall time per frame on the low-power machine and 7 µs on the
arm64 one, under 0.2% of the time the frames play for. Most of it is reading the RPU: on the
low-power machine its 1,797 RPUs took 18 ms to read alone and 25 ms to read, rewrite and write.
It runs on the writing thread; on the reading thread the low-power machine's copy took 90.4 ms.
