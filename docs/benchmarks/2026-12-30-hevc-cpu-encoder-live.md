# H.265 on the processor as fast as it is played, 2026-12-30

`pieria transcode --encoder cpu --codec h265 --speed live` against ffmpeg with libx265 at its
fastest presets, and against Pieria's usual speed.

- At 1920x1080 the whole job takes 0.62 to 0.77 of the playing time on four low-power x86-64 cores
  at 3 to 6 Mbit/s and 8 bits. libx265 `ultrafast` takes 1.43 to 1.72, with over twice the memory.
- At 10 bits it takes 0.80 to 0.91 there, which leaves little room.
- At the same VMAF its streams take 26.5 % fewer bits than libx265 `ultrafast` on the twelve
  excerpts it was tuned on, and at the same SSIM 32.6 %. On twelve others it is 28.9 and 32.9 %. It
  is ahead by both on every one. Of six more at 1920x1080 one is 0.8 % behind by SSIM.
- Against the usual speed it takes 10.2 % more bits by VMAF and 20.8 % by SSIM on the mean of the
  24, and up to 22 and 50 % at 1920x1080.
- Streams at the usual speed are the same bytes as before.

## How it was measured

Clips have 24 pictures a second. The cap is the rate and the buffer two seconds of it unless said.
VMAF is libvmaf's default model through ffmpeg, the mean of all pictures. SSIM is of all planes by
ffmpeg's filter, in decibels of 1 − SSIM. Differences in bits are BD-rates by `bench/bd_rate.py`
over 0.25, 0.5, 1 and 2 Mbit/s at 640x360, 0.6, 1.2, 2.4 and 4.8 at 1280x534, 1280x544 and 1920x816,
and 1.5, 3, 6 and 12 at 1920x1080. Under zero is fewer bits than libx265 `ultrafast`.

F is Sintel and A is Big Buck Bunny (both Blender Foundation, CC BY 3.0), by the second an excerpt
starts at. T is live action, from Tears of Steel ((CC) Blender Foundation, mango.blender.org, CC BY
3.0). F is 1280x544 and A 640x360 unless said.

**The clips at 1920x1080 are enlarged.** No film at hand has that size and shape, so they are the
middle of a wider picture, 1.24 times its size for F and 1.35 for T. They have less fine detail
than a film made at that size, which may favour any encoder's speed. How they compare with a native
one wasn't measured. The two of 30 seconds are H.264 with AC-3 sound, and the three excerpts below
are of the same scenes, so the whole jobs aren't independent of the tuning.

## Speed and memory of the whole job

30 seconds at 1920x1080: decoding H.264, encoding, sound to AAC, and an MP4 file. x86-64, 4 cores,
SSE4.2 and no AVX, the machine reserved, a load average under 1 before each group, four threads.
Medians, with the count of runs. Pieria and `ultrafast` at 4 Mbit/s took turns.

Wall time, processor time and peak memory:

| Clip | Mbit/s | Live | libx265 `ultrafast` | Live, of playing time |
|---|---:|---:|---:|---:|
| F 300 | 3 | 20.1 s, 78.6 s, 190 MiB (3) | 42.8 s, 167.4 s, 440 MiB (2) | 0.67 |
| F 300 | 4 | 20.8 s, 81.6 s, 192 MiB (3) | 45.2 s, 177.0 s, 438 MiB (11) | 0.69 |
| F 300 | 6 | 22.9 s, 90.1 s, 193 MiB (3) | 48.4 s, 189.0 s, 436 MiB (2) | 0.77 |
| T 240 | 3 | 18.7 s, 73.2 s, 189 MiB (3) | 43.0 s, 167.2 s, 436 MiB (2) | 0.62 |
| T 240 | 4 | 19.5 s, 76.5 s, 193 MiB (3) | 46.2 s, 180.5 s, 434 MiB (11) | 0.65 |
| T 240 | 6 | 20.4 s, 79.8 s, 197 MiB (3) | 51.5 s, 200.4 s, 432 MiB (2) | 0.68 |

The rest at 4 Mbit/s:

| Encoder | F 300 | T 240 |
|---|---:|---:|
| Pieria, usual speed | 87.4 s, 345.3 s, 192 MiB (2) | 74.4 s, 294.1 s, 194 MiB (2) |
| libx265 `veryfast` | 95.8 s, 371.0 s, 564 MiB (2) | 88.6 s, 345.3 s, 560 MiB (2) |
| libx265 `superfast` | 58.8 s, 230.1 s, 474 MiB (2) | 58.9 s, 230.8 s, 468 MiB (2) |

Smaller pictures are given more care, so they take longer than their size says, and here they are
resized too. Live, from the same two files:

| Picture | Mbit/s | F 300 | T 240 | Of playing time |
|---|---:|---:|---:|---:|
| 1280x720 | 4 | 20.1 s, 79.2 s, 149 MiB (3) | 20.6 s, 81.4 s, 149 MiB (3) | 0.67, 0.69 |
| 1280x720 | 2 | 19.0 s, 75.0 s, 148 MiB (3) | 17.7 s, 69.8 s, 146 MiB (3) | 0.63, 0.59 |
| 968x544 | 1.5 | 16.1 s, 63.5 s, 119 MiB (3) | 15.2 s, 59.8 s, 121 MiB (3) | 0.54, 0.51 |

At 10 bits, F 300 as HEVC in Main 10:

| Mbit/s | Live | libx265 `ultrafast` | Live, of playing time |
|---:|---:|---:|---:|
| 3 | 24.1 s, 94.4 s, 321 MiB (2) |  | 0.80 |
| 4 | 25.0 s, 97.8 s, 322 MiB (2) | 60.3 s, 235.9 s, 617 MiB (1) | 0.83 |
| 6 | 27.2 s, 106.2 s, 320 MiB (2) |  | 0.91 |

The usual speed takes 97.7 s and 319 MiB there at 4 Mbit/s, in one run. How good these streams are
wasn't compared from this file, as it was made with libx265 `ultrafast`, which favours that: in F
315 live took 13 % more bits than `ultrafast` by SSIM from it, and 3 % fewer from the file it was
made of. The 10-bit excerpts below come from other sources.

The look ahead has kernels for SSE4.1 now, which the usual speed has too. For 96 pictures of
1920x1080 it took 3,657 million cycles there before and takes 1,174.

## Quality of the same jobs

Those files, each against the file it was made from:

| Clip | Mbit/s | Encoder | kbit/s | VMAF | Least VMAF of a picture | SSIM |
|---|---:|---|---:|---:|---:|---:|
| F 300 | 3 | live | 3,076 | 99.27 | 87.2 | 0.9913 (20.60 dB) |
| F 300 | 3 | `ultrafast` | 3,037 | 99.08 | 80.1 | 0.9907 (20.33 dB) |
| F 300 | 4 | live | 4,120 | 99.62 | 92.2 | 0.9924 (21.22 dB) |
| F 300 | 4 | `ultrafast` | 4,054 | 99.50 | 85.7 | 0.9921 (21.01 dB) |
| F 300 | 4 | `superfast` | 4,052 | 99.64 | 92.8 | 0.9925 (21.26 dB) |
| F 300 | 4 | `veryfast` | 4,031 | 99.52 | 93.2 | 0.9931 (21.62 dB) |
| F 300 | 4 | usual speed | 4,106 | 99.73 | 94.5 | 0.9937 (22.03 dB) |
| F 300 | 6 | live | 6,181 | 99.83 | 94.8 | 0.9939 (22.12 dB) |
| F 300 | 6 | `ultrafast` | 6,084 | 99.76 | 91.1 | 0.9936 (21.91 dB) |
| T 240 | 3 | live | 3,080 | 94.05 | 84.0 | 0.9804 (17.08 dB) |
| T 240 | 3 | `ultrafast` | 3,046 | 93.59 | 69.4 | 0.9758 (16.17 dB) |
| T 240 | 4 | live | 4,094 | 95.79 | 86.9 | 0.9833 (17.77 dB) |
| T 240 | 4 | `ultrafast` | 4,062 | 95.46 | 77.5 | 0.9795 (16.89 dB) |
| T 240 | 4 | `superfast` | 4,060 | 96.19 | 85.4 | 0.9811 (17.24 dB) |
| T 240 | 4 | `veryfast` | 4,059 | 95.65 | 83.9 | 0.9836 (17.86 dB) |
| T 240 | 4 | usual speed | 4,091 | 96.45 | 86.9 | 0.9854 (18.34 dB) |
| T 240 | 6 | live | 6,119 | 97.50 | 90.0 | 0.9864 (18.67 dB) |
| T 240 | 6 | `ultrafast` | 6,091 | 97.22 | 78.0 | 0.9838 (17.90 dB) |

## Bits at the same quality

The mode was tuned on these, by both metrics:

| Excerpt | Live: VMAF, SSIM | Usual: VMAF, SSIM |
|---|---:|---:|
| T 1 | -25.8 %, -43.8 % | -25.9 %, -48.9 % |
| T 2 | -22.6 %, -28.3 % | -24.6 %, -35.7 % |
| T 3 | -18.5 %, -24.9 % | -25.2 %, -37.5 % |
| F 150 | -41.2 %, -33.9 % | -45.6 %, -42.4 % |
| F 420 | -15.4 %, -26.8 % | -24.7 %, -40.1 % |
| F 610 | -27.4 %, -43.6 % | -31.7 %, -47.7 % |
| F 60 | -25.5 %, -23.9 % | -34.5 %, -38.3 % |
| A 60 | -35.8 %, -39.7 % | -41.1 %, -48.9 % |
| A 330 | -33.5 %, -43.9 % | -39.9 %, -51.9 % |
| F 300, 1920x1080 | -25.0 %, -33.4 % | -38.2 %, -53.3 % |
| T 250, 1920x1080 | -14.3 %, -32.8 % | -23.6 %, -45.0 % |
| F 320, 1920x1080 | -33.1 %, -16.6 % | -48.8 %, -44.9 % |
| mean | -26.5 %, -32.6 % | -33.6 %, -44.6 % |

These were kept to check with. F 250 was behind `ultrafast` by 4 % while one set of limits held for
all sizes, and showed that they have to go by size and rate, so it had a part. The last changes, for
the time of pictures of 1280x720 and the quality at 1920x1080, were checked on all 24. A 150 is
there twice, and F 60 is a tuned one at 10 bits:

| Excerpt | Live: VMAF, SSIM | Usual: VMAF, SSIM |
|---|---:|---:|
| F 250 | -10.6 %, -11.4 % | -20.5 %, -26.7 % |
| F 520 | -30.8 %, -38.2 % | -34.7 %, -45.5 % |
| A 150 | -40.4 %, -48.7 % | -44.5 %, -54.7 % |
| F 700, 1920x816 | -23.8 %, -37.3 % | -34.1 %, -50.7 % |
| F 60, 10 bits | -22.9 %, -20.0 % | -32.0 %, -34.8 % |
| F 170, 10 bits | -26.6 %, -32.9 % | -33.7 %, -42.4 % |
| F 280 | -22.3 %, -33.0 % | -27.8 %, -42.7 % |
| F 390 | -29.2 %, -18.3 % | -34.5 %, -29.3 % |
| F 500 | -36.1 %, -37.5 % | -41.3 %, -45.4 % |
| F 730 | -40.3 %, -44.1 % | -46.6 %, -51.8 % |
| A 150, half as long | -32.9 %, -47.7 % | -39.3 %, -55.2 % |
| A 420 | -30.5 %, -25.8 % | -35.8 %, -34.0 % |
| mean | -28.9 %, -32.9 % | -35.4 %, -42.8 % |

The faster presets of libx265 and Pieria's usual speed over the same `ultrafast` streams, means of
VMAF and SSIM:

| Encoder | Twelve tuned on | Twelve others |
|---|---:|---:|
| live | -26.5 %, -32.6 % | -28.9 %, -32.9 % |
| usual speed | -33.6 %, -44.6 % | -35.4 %, -42.8 % |
| libx265 `superfast` | -23.0 %, -23.2 % | -25.1 %, -23.8 % |
| libx265 `veryfast` | -18.2 %, -35.5 % | -22.0 %, -33.6 % |

At 3, 4.5, 6 and 9 Mbit/s alone the three at 1920x1080 are:

| Excerpt | Live | Usual | `superfast` | `veryfast` |
|---|---:|---:|---:|---:|
| F 300, 1920x1080 | -29.9 %, -32.0 % | -40.3 %, -53.8 % | -37.0 %, -19.2 % | -28.9 %, -39.5 % |
| T 250, 1920x1080 | -10.6 %, -30.8 % | -21.2 %, -43.7 % | -14.5 %, -11.5 % | -7.2 %, -31.0 % |
| F 320, 1920x1080 | -44.3 %, -16.5 % | -53.6 %, -44.8 % | +1.5 %, -10.6 % | +6.1 %, -26.4 % |
| mean | -28.3 %, -26.4 % | -38.4 %, -47.4 % | -16.7 %, -13.8 % | -10.0 %, -32.3 % |

Six more were cut from the file of 30 seconds after the mode was tuned, at 3, 4 and 6 Mbit/s. They
are easy film, at a VMAF of 98 and up, and the lead is smaller there: F 308 is where live is behind
by one of the two metrics, by SSIM. F 308 and F 315 had a part in the last change, which weighs a
bit for more against a sample.

| Excerpt | Live | Usual |
|---|---:|---:|
| F 300 | -27.9 %, -31.3 % | -40.9 %, too far ahead |
| F 308 | -2.4 %, +0.8 % | -14.2 %, -26.5 % |
| F 315 | -6.4 %, -8.6 % | -22.5 %, -28.9 % |
| F 324 | -22.8 %, -10.4 % | -34.5 %, -35.2 % |
| F 300, 10 bits | -29.7 %, -22.9 % | -44.5 %, -46.1 % |
| F 315, 10 bits | -6.4 %, -3.0 % | -24.4 %, -25.6 % |
| mean | -15.9 %, -12.6 % | -30.2 %, -32.5 % |

The usual speed's SSIM on F 300 is above all of `ultrafast`'s at these rates, so there is nothing to
compare; its mean is of the other five.

The three at 1920x1080 it was tuned on, made 1280x720, at 1.5, 2.5, 4 and 6 Mbit/s:

| Excerpt | Live | Usual |
|---|---:|---:|
| F 300 | -20.0 %, -27.9 % | -25.6 %, -43.3 % |
| T 250 | -18.5 %, -29.8 % | -21.1 %, -38.6 % |
| F 320 | -42.2 %, -24.9 % | -47.5 %, -45.3 % |
| mean | -26.9 %, -27.5 % | -31.4 %, -42.4 % |

## The worst block of a picture

The mean squared error of the worst 64x64 block of luma, on average over the pictures and at most:

| Excerpt | kbit/s | Live | Usual speed | `ultrafast` |
|---|---:|---:|---:|---:|
| T 1 | 1,200 | 7.7, 17.7 | 7.4, 27.4 | 11.0, 79.7 |
| T 2 | 1,200 | 70.3, 126.8 | 61.4, 110.7 | 72.1, 111.2 |
| T 3 | 1,200 | 26.4, 124.1 | 21.9, 118.2 | 26.0, 98.7 |
| F 150 | 1,200 | 6.3, 109.2 | 6.3, 205.6 | 6.3, 29.5 |
| F 420 | 1,200 | 2.3, 10.4 | 1.9, 10.4 | 1.8, 12.4 |
| F 610 | 1,200 | 25.0, 74.1 | 23.1, 84.1 | 26.7, 114.3 |
| F 60 | 1,200 | 8.7, 20.8 | 7.4, 22.2 | 8.6, 23.9 |
| A 60 | 500 | 8.0, 46.8 | 6.1, 27.2 | 8.0, 29.0 |
| A 330 | 500 | 11.3, 510.6 | 10.1, 498.4 | 9.0, 76.6 |
| F 300, 1920x1080 | 3,000 | 9.2, 35.2 | 7.3, 31.4 | 10.8, 70.6 |
| F 300, 1920x1080 | 6,000 | 3.8, 12.8 | 2.9, 11.4 | 4.5, 29.5 |
| T 250, 1920x1080 | 3,000 | 19.8, 76.4 | 18.4, 68.9 | 18.8, 62.7 |
| T 250, 1920x1080 | 6,000 | 10.6, 30.3 | 9.5, 28.8 | 9.4, 30.9 |
| F 320, 1920x1080 | 3,000 | 15.7, 39.3 | 11.4, 24.8 | 17.1, 75.8 |
| F 320, 1920x1080 | 6,000 | 6.5, 16.2 | 4.6, 11.3 | 7.0, 21.8 |

On A 330 the most is in one picture where the rate runs out after a scene cut, at both speeds.

## Rate and buffer

With two seconds of the rate the buffer is never under 22 % full on the 24 excerpts, at either
speed. The farthest any ends from its rate is 14 %, at both speeds. With the cap at twice the rate
and four seconds of buffer, on eight excerpts, it is never under 48 % at either speed.

With one second it runs empty on A 60 at 0.25 Mbit/s, by 8 % where the usual speed does by 5. F 420
ends 62 % under 4.8 Mbit/s there, and the usual speed 64 % under. Live streams are ahead of
`ultrafast` on all eight there too, but on F 420 by only 0.3 % by VMAF.
