# H.265 encoded on the processor by `pieria transcode`, 2026-12-28

`pieria transcode --encoder cpu --codec h265` against ffmpeg with libx265 `veryfast`, the whole job:
decoding, resizing, encoding, sound and segments. At the same bytes SSIM is the same or up to
0.0004 higher, with 31 to 37 % of ffmpeg's memory. With the encoder's vector code
(`2026-12-28-hevc-cpu-encoder-speed-two.md`) the three jobs end 2 to 11 % sooner than ffmpeg on a
low-power x86-64 machine, which meets the speed rule (`docs/decisions/speed-and-memory.md`) there.
Before it they took 50 to 83 % longer. On aarch64 only the encoder from before was measured.

## Method

- **Jobs:** the three H.265 jobs of `bench/compare.py` named below, on its clips: 30 s of 1920x818 at
  24 pictures a second, H.264 at 8 bits or HDR10 H.265 at 10. Segments of 6 s in fMP4 with a key
  picture at each start, and stereo AAC.
- **Rates:** 1.5 Mbit/s at 1276x544 and 3 Mbit/s at 1920x818. ffmpeg has `-b:v` and `-maxrate` at the
  rate and `-bufsize` at twice it; Pieria has `--rate-control cbr`, which is the same cap and
  buffer. Pieria's rate is raised until both spend the same bytes, as the harness does.
- **Machines:** aarch64 with 16 cores and other work on it (load 5 when the runs began), medians of
  three runs; and an idle low-power x86-64 machine with 4 cores and no AVX, medians of two. The
  two sides take turns, each at its default threads.
- **Versions:** ffmpeg 9.0.2 on aarch64 and 9.1 on x86-64. Pieria is a release build.

## With the encoder's vector code

The low-power x86-64 machine, the same method. Pieria's figure first, then ffmpeg's.

| Job | Wall (s) | Ratio | Processor (s) | Peak (MiB) | First segment (s) | SSIM |
|---|---:|---:|---:|---:|---:|---:|
| to H.265, 544 lines | 26.0 / 27.6 | 0.94 | 102.0 / 102.9 | 122 / 338 | 7.15 / 7.49 | 0.9938 / 0.9938 |
| to H.265 at its own size | 54.7 / 56.1 | 0.98 | 215.7 / 217.4 | 180 / 504 | 14.31 / 14.67 | 0.9951 / 0.9948 |
| HDR10 kept, 544 lines | 31.7 / 35.8 | 0.89 | 123.7 / 134.1 | 176 / 473 | 9.56 / 10.13 | 0.9954 / 0.9953 |

The clip lasts 30 seconds, so only the 544-line 8-bit job keeps up with playback, for either.

## Shrinking a file: `--quality`

The same clips at their own size, whole, into Matroska, on the low-power x86-64 machine, one run
each: `--codec h265 --encoder cpu --quality N` against `libx265 -preset medium -crf 20`, with
nothing said of key pictures to either.

| Clip | Encoder | Wall (s) | Processor (s) | Peak (MiB) | Video (bytes) | SSIM |
|---|---|---:|---:|---:|---:|---:|
| 8 bits | Pieria, 18 | 53.8 | 209.9 | 177 | 7,024,664 | 0.994550 |
| 8 bits | Pieria, 20 | 45.9 | 178.7 | 172 | 5,187,650 | 0.993585 |
| 8 bits | Pieria, 22 | 39.4 | 153.3 | 171 | 3,813,138 | 0.992452 |
| 8 bits | libx265, 20 | 54.6 | 212.9 | 498 | 5,088,309 | 0.993554 |
| HDR10 | Pieria, 18 | 48.1 | 188.4 | 289 | 3,872,034 | 0.998064 |
| HDR10 | Pieria, 20 | 42.6 | 166.3 | 291 | 3,022,938 | 0.997539 |
| HDR10 | Pieria, 22 | 38.0 | 148.2 | 281 | 2,316,983 | 0.996850 |
| HDR10 | libx265, 20 | 66.8 | 259.2 | 776 | 3,056,527 | 0.997706 |

At libx265's SSIM, read off between Pieria's own points, Pieria's files are **1.1 % larger at 8 bits
and 7.0 % larger in HDR10**, in 0.84 and about 0.69 of the time. They were 2.9 % and 9.7 % larger
while a key picture was also asked for every six seconds on the clock: 13 of them, where 10 are
made now. libx265 makes 7 of the 8-bit clip, as it lets up to 250 pictures pass between two.

## After the work on dense content

With the encoder of `2026-12-28-hevc-cpu-encoder-dense.md`, on the same machine by the same methods.
To a rate, medians of two runs, Pieria's figure first:

| Job | Wall (s) | Ratio | Processor (s) | Peak (MiB) | First segment (s) | SSIM |
|---|---:|---:|---:|---:|---:|---:|
| to H.265, 544 lines | 25.8 / 27.6 | 0.94 | 101.4 / 103.3 | 115 / 338 | 7.03 / 7.43 | 0.9940 / 0.9938 |
| to H.265 at its own size | 53.8 / 56.0 | 0.96 | 212.2 / 217.4 | 174 / 503 | 14.07 / 14.65 | 0.9952 / 0.9948 |
| HDR10 kept, 544 lines | 30.1 / 35.2 | 0.86 | 118.4 / 133.1 | 178 / 467 | 9.01 / 9.96 | 0.9954 / 0.9953 |

With `--quality`, one run each, against the runs of libx265 above:

| Clip | Encoder | Wall (s) | Processor (s) | Peak (MiB) | Video (bytes) | SSIM |
|---|---|---:|---:|---:|---:|---:|
| 8 bits | Pieria, 18 | 46.7 | 182.9 | 175 | 6,203,775 | 0.994374 |
| 8 bits | Pieria, 19 | 43.0 | 168.6 | 175 | 5,351,722 | 0.993914 |
| 8 bits | Pieria, 20 | 39.9 | 156.2 | 170 | 4,618,594 | 0.993418 |
| HDR10 | Pieria, 18 | 42.5 | 166.4 | 280 | 3,502,742 | 0.998012 |
| HDR10 | Pieria, 19 | 40.1 | 157.1 | 281 | 3,108,450 | 0.997759 |
| HDR10 | Pieria, 20 | 37.7 | 147.6 | 291 | 2,746,692 | 0.997480 |

At libx265's SSIM, read off between those points, the files are 5.5 % smaller than libx265's at 8 bits
and 0.7 % smaller in HDR10, in 0.75 and 0.59 of its time.

## Before it

On both machines, Pieria's figure first.

| Machine | Job | Wall (s) | Ratio | Processor (s) | Peak (MiB) | First segment (s) | SSIM |
|---|---|---:|---:|---:|---:|---:|---:|
| aarch64 | to H.265, 544 lines | 5.24 / 5.02 | 1.04 | 51.0 / 28.5 | 199 / 644 | 1.32 / 1.37 | 0.9939 / 0.9937 |
| aarch64 | to H.265 at its own size | 9.62 / 7.20 | 1.34 | 108.6 / 62.1 | 283 / 859 | 2.41 / 1.95 | 0.9951 / 0.9947 |
| aarch64 | HDR10 kept, 544 lines | 5.18 / 6.19 | 0.84 | 52.8 / 40.2 | 288 / 818 | 1.44 / 1.77 | 0.9958 / 0.9957 |
| x86-64 | to H.265, 544 lines | 41.6 / 27.7 | 1.50 | 163.0 / 103.5 | 112 / 336 | 11.06 / 7.46 | 0.9938 / 0.9938 |
| x86-64 | to H.265 at its own size | 90.8 / 56.6 | 1.60 | 356.5 / 218.0 | 172 / 503 | 23.29 / 14.84 | 0.9951 / 0.9948 |
| x86-64 | HDR10 kept, 544 lines | 65.5 / 35.8 | 1.83 | 256.5 / 134.3 | 176 / 470 | 19.69 / 10.14 | 0.9954 / 0.9953 |

**Both undershoot the rate on this clip, and Pieria by more at 10 bits.** Asked for 1.5 Mbit/s at 544
lines, Pieria spent 1.38 on the 8-bit clip and libx265 1.41. On the HDR10 clip Pieria spent 1.16 and
libx265 1.34, so there Pieria was asked for 26 % more to spend the same bytes. Most of the gap is
between seconds 12 and 18. That was a limit on how fine quantisers go, which is gone
(`2026-12-28-hevc-cpu-encoder-easy.md`).

## What was checked

ffmpeg and ffprobe read 14 outputs on aarch64: segments as fMP4 and MPEG-TS, and whole MP4 and
Matroska files; from H.264, H.265, AV1 and MPEG-2, at 8 and 10 bits, at a rate and at a constant
quantiser, resized, with subtitles, and tone-mapped.

- All 720 pictures were there once, within a millisecond of the source's times moved on by one
  offset, and ffmpeg decoded each file without a warning.
- `pieria-hevc` and ffmpeg decoded the same samples.
- HDR10 outputs gave the source's BT.2020, PQ, mastering display, MaxCLL and MaxFALL. The
  tone-mapped one gave BT.709 and no light.
- On the x86-64 machine, three jobs held to one processor made the same bytes as on four.
- There too, an 8-bit H.264 and a 10-bit H.265 clip decoded through VA-API and encoded on the
  processor gave the pictures they give decoded on the processor. The HDR10 clip gave the same
  pictures on both machines.

Where VA-API decodes and no Vulkan device does, `--api auto` with `--encoder cpu` and a new size ends
with status 4, for H.264 and H.265 outputs alike, and so did builds before this one for H.264.
`--api cpu` does those jobs.
