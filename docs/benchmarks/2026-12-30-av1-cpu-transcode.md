# AV1 on the processor through transcode, 2026-12-30

Whole jobs of `pieria transcode --encoder cpu --codec av1` against ffmpeg with libsvtav1 at
`-preset 10`, at equal bytes.

- On 16 fast aarch64 cores Pieria takes 1.3 to 2.3 times SVT-AV1's wall time, and a fifth of its
  memory. The speed rule (`docs/decisions/speed-and-memory.md`) isn't met there.
- On four low-power x86-64 cores it takes 0.42 to 0.55 of SVT-AV1's wall time and a sixth to a
  fifth of its memory. SVT-AV1 ran there without its vector code (below).
- At equal bytes its pictures have less SSIM than SVT-AV1's in all five jobs. By VMAF it is 0.8 to
  1.3 points behind at the three lower rates, and 0.4 to 0.6 ahead at 10 MB for 30 seconds.
- At 720 lines and SVT-AV1's 5.1 MB, Pieria would need about 31 % more bytes for the same VMAF and
  69 % more for the same luma SSIM, read between its two rates.

## How it was measured

30 seconds, 720 pictures at 24 a second, from the files `bench/compare_files.py` makes: decoded,
scaled where said, encoded, sound made AAC, and five fMP4 segments that start with key pictures.
ffmpeg is 9.0 on aarch64 and 9.1 on x86-64, given `-preset 10 -dolbyvision 0`, a bit rate and key
pictures every six seconds. SVT-AV1 misses the rate it is asked for, so it was asked for other
rates until its video had Pieria's bytes, within 3 % on aarch64 and 5 % on x86-64. The programs took
turns and times are medians. VMAF is libvmaf's default model, the mean of all pictures, and both
metrics are against ffmpeg's own scaling of the source, which favours ffmpeg slightly.

## aarch64, 12 fast and 4 slower cores

Five runs. The machine was in use: its load average before and after was 14 to 30, much of it these
jobs. Pieria's number is first.

| Job | Bytes, MB | Wall, s | Processor, s | Peak, MiB | SSIM, luma | VMAF |
|---|---|---|---|---|---|---|
| H.264 to 720 lines | 5.23 / 5.10 | 1.95 / 1.06 | 21.6 / 12.5 | 172 / 902 | 0.9843 / 0.9889 | 90.35 / 91.66 |
| the same, 3 Mbit/s | 10.34 / 10.38 | 2.40 / 1.15 | 26.9 / 12.7 | 180 / 908 | 0.9901 / 0.9914 | 94.00 / 93.59 |
| H.264 at its own 1920x818 | 10.36 / 10.46 | 2.74 / 1.21 | 29.8 / 13.3 | 189 / 1,066 | 0.9893 / 0.9910 | 93.65 / 93.07 |
| 10-bit H.265 to 720 lines | 5.32 / 5.30 | 1.99 / 1.56 | 22.7 / 19.1 | 207 / 1,160 | 0.9895 / 0.9934 | 91.42 / 92.76 |
| HDR10 to 544 lines | 5.28 / 5.31 | 1.69 / 1.30 | 18.8 / 15.1 | 187 / 846 | 0.9938 / 0.9948 | 92.95 / 93.73 |

## x86-64, four low-power cores without AVX

The machine was reserved, with a load average under 1 before each job. Three runs for the first and last,
two for the others. SVT-AV1 was given `-svtav1-params asm=c`, its plain code, so how it does with
vector code isn't known from this. Pictures weren't scored here.

| Job | Bytes, MB | Wall, s | Processor, s | Peak, MiB |
|---|---|---|---|---|
| H.264 to 720 lines | 5.23 / 5.29 | 16.2 / 38.3 | 59.5 / 132.6 | 124 / 698 |
| H.264 at its own 1920x818 | 10.36 / 10.05 | 21.2 / 45.8 | 78.0 / 159.3 | 139 / 814 |
| 10-bit H.265 to 720 lines | 5.34 / 5.56 | 18.4 / 42.9 | 67.0 / 155.7 | 152 / 925 |
| HDR10 to 544 lines | 5.28 / 5.15 | 14.6 / 26.4 | 52.9 / 94.0 | 123 / 690 |

All of Pieria's are done in less than the 30 seconds they play for.

## What was tried within the encoder as it is

Encoding alone, of raw 8-bit pictures of 1690x720 at 1.5 Mbit/s on the aarch64 machine:

| Setting | Bytes, MB | Wall, s | SSIM, luma | VMAF |
|---|---|---|---|---|
| preset 5, 2 x 2 tiles, carried CDFs (taken) | 5.24 | 1.84 | 0.9833 | 90.27 |
| without carried CDFs | 5.24 | about 2.0 | 0.9828 | 90.04 |
| one tile | 5.24 | 2.02 | 0.9831 | 90.25 |
| with loop restoration | 5.24 | 14.0 | 0.9836 | 89.66 |
| preset 4 | 5.29 | 30.4 | 0.9889 | 93.99 |

Preset 4's pictures score above SVT-AV1's by VMAF, at some thirty times its time. No setting
gives both, so meeting the rule takes a change to the encoder. Its preset 5 predicts each picture
from the one before alone; whether that is where the bits go wasn't measured.

Seconds by threads, for the setting taken:

| 1 | 4 | 6 | 8 | 10 | 12 | 14 | 16 |
|---|---|---|---|---|---|---|---|
| 12.2 | 3.8 | 2.9 | 2.4 | 2.1 | 1.85 | 1.85 | 1.86 |

## Decoded

dav1d and `pieria-av1dec` put out the same samples for the 2,880 pictures of four of the streams
above (all but the 3 Mbit/s one), neither with an error. ffprobe reads the HDR10 job's colours, mastering display and
content light level back as the source has them.
