# Loudness of Opus against Melete's ffmpeg run, 2026-12-06

`pieria loudness FILE` against the run Melete makes for ReplayGain at import, as in
`2026-12-05-loudness.md`:

```sh
ffmpeg -hide_banner -nostats -v info -nostdin -i file:FILE -vn -map 0:a:0 \
  -af loudnorm=print_format=json -f null -
```

Timed with `bench/benchmark.py --jobs loudness --runs 5`: the median wall time and CPU time
(user and system) of the last four runs, and the largest peak memory, from `os.wait4` on the
desktop and GNU time on Linux. Pieria was built as the project builds Linux binaries, static
`x86_64-unknown-linux-musl` with no `target-cpu`, and natively on the desktop. `pieria loudness`
decodes on a thread of its own and, for Ogg, reads packets and decodes a surround track's
streams through `decode_threaded`.

## Files

The five-minute stereo 128 kbit/s and 5.1 256 kbit/s encodes of `2026-12-06-opus-decode.md`,
made the same way but written to Ogg (`.opus`), then copied with `-c copy` into Matroska, and
the stereo one into MP4. Each machine made its own with its own ffmpeg.

## Times

Wall time, with CPU time in brackets, in seconds; peak memory in MiB.

arm64 desktop, ffmpeg 9.0.2:

| File | Pieria | ffmpeg | Peak: Pieria / ffmpeg |
|---|---|---|---|
| Stereo, Ogg | 0.452 (0.834) | 8.394 (9.039) | 8.9 / 67.8 |
| Stereo, Matroska | 0.454 (0.836) | 8.392 (9.034) | 5.6 / 68.0 |
| Stereo, MP4 | 0.443 (0.813) | 8.370 (9.006) | 5.6 / 67.7 |
| 5.1, Ogg | 1.208 (2.441) | 21.680 (23.276) | 15.5 / 171.3 |
| 5.1, Matroska | 1.221 (2.366) | 21.628 (23.226) | 8.8 / 171.1 |

Low-power x86-64 (4 cores, SSE4.2, no AVX), Linux, ffmpeg 9.1:

| File | Pieria | ffmpeg | Peak: Pieria / ffmpeg |
|---|---|---|---|
| Stereo, Ogg | 1.070 (2.080) | 12.695 (14.390) | 10.6 / 94.7 |
| Stereo, Matroska | 1.055 (2.030) | 12.702 (14.420) | 7.6 / 94.7 |
| Stereo, MP4 | 1.056 (2.030) | 12.716 (14.410) | 7.7 / 95.7 |
| 5.1, Ogg | 3.057 (6.565) | 55.226 (58.900) | 14.5 / 185.1 |
| 5.1, Matroska | 3.400 (6.470) | 55.186 (58.870) | 10.4 / 185.0 |

Pieria takes 5 % to 6 % of ffmpeg's wall time on the desktop and 6 % to 8 % on the x86-64
machine, 9 % to 15 % of its CPU time, and 6 % to 13 % of its peak memory. In Matroska a
surround track's streams decode on the decoding thread alone, which costs 0.34 s on the x86-64
machine against Ogg's threaded decoding and nothing measurable on the desktop.

## Agreement

On the desktop, Pieria measured the stereo Ogg file at -13.62 LUFS and -6.29 dBTP, where
ffmpeg's `loudnorm` printed -13.64 and -6.29; the 5.1 file at -11.16 and -5.76, where it
printed -11.19 and -5.76. Both decoded 14,400,000 samples per channel from Ogg and Matroska, as
ffmpeg did, and 14,400,648 from MP4, as ffmpeg did (`docs/observations/opus-in-containers.md`).
