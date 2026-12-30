# H.265 encoding on the processor: a rate's quality by VMAF, 2026-12-30

`pieria-hevcenc` held to a bit rate, before and after it chooses levels by their cost there too.
Before is the encoder of `2026-12-28-hevc-cpu-encoder-easy.md`. libx265 is ffmpeg's at `-preset
veryfast`, with the same rate, cap, buffer and key pictures.

- Against libx265 `veryfast` eleven excerpts take 16.6 % fewer bits at the same VMAF and 11.1 %
  fewer at the same SSIM. They took 8.4 % more and 5.3 % fewer: SSIM alone had hidden a loss.
- Eight more, seven of which had no part in choosing a setting, take 14.1 and 11.7 % fewer.
- The two hard clips that were behind at 0.25 to 0.8 Mbit/s are ahead by both metrics.
- A fade to black still ends 7 to 9 % under its rate, where libx265 is 3 to 7 % under at 8 bits.
  It has more VMAF and more SSIM than libx265's all the same.
- On low-power x86-64 it takes 0.71 to 1.00 times libx265's wall time, with a quarter of its memory
  or less.

## How it was measured

Clips have 24 pictures a second and a key picture every 144. The cap is the rate and the buffer two
seconds of it unless said. VMAF is libvmaf's default model through ffmpeg, the mean of all pictures.
SSIM is of all planes by ffmpeg's filter, in decibels of 1 − SSIM. Differences in bits are BD-rates
by `bench/bd_rate.py` over 0.25, 0.5, 1 and 2 Mbit/s at 640x360 and 0.6, 1.2, 2.4 and 4.8 at the
larger sizes. Under zero is fewer bits than libx265.

F is Sintel and A is Big Buck Bunny (both Blender Foundation, CC BY 3.0), by the second an excerpt
starts at. T is live action, three excerpts of Tears of Steel ((CC) Blender Foundation,
mango.blender.org, CC BY 3.0) of 144 pictures at 1280x534. Excerpts of F have 144 pictures at
1280x544 and of A 240 at 640x360.

## Against libx265 `veryfast`

The settings were chosen on these, by both metrics, and on the opening, the animation and the fades
below:

| Excerpt | Before: VMAF, SSIM | Now: VMAF, SSIM |
|---|---:|---:|
| F 150 | +39.8 %, +26.4 % | -30.5 %, +1.0 % |
| F 420 | +22.7 %, -11.8 % | -11.5 %, -11.5 % |
| F 610 | +15.4 %, -0.3 % | -6.3 %, -5.9 % |
| A 60 | +11.4 %, -4.2 % | -10.9 %, -7.8 % |
| A 330 | +2.8 %, -9.8 % | -17.4 %, -15.2 % |
| F 60 | -6.8 %, -13.4 % | -21.7 %, -14.9 % |
| F 250 | -8.3 %, -17.1 % | -19.4 %, -18.7 % |
| F 520 | -0.2 %, -13.5 % | -21.7 %, -18.9 % |
| T 1 | +10.5 %, +0.1 % | -15.3 %, -7.7 % |
| T 2 | +3.6 %, -4.5 % | -13.7 %, -8.6 % |
| T 3 | +1.7 %, -10.3 % | -14.7 %, -13.5 % |
| mean | +8.4 %, -5.3 % | -16.6 %, -11.1 % |

These were kept to check them with. Only A 300 had a part in one choice, the quantiser from which
ways to code a block are no longer left out for time. They have 720 pictures, and the faded ones 480
with a fade to black made over the last three seconds:

| Excerpt | Before: VMAF, SSIM | Now: VMAF, SSIM |
|---|---:|---:|
| F 480 | +0.3 %, -16.6 % | -19.2 %, -19.9 % |
| F 630 | +8.1 %, -11.0 % | -15.5 %, -14.3 % |
| F 20 | +1.1 %, -17.0 % | -18.2 %, -17.7 % |
| A 30 | +9.6 %, -4.4 % | -8.7 %, -8.5 % |
| A 300 | +11.0 %, +0.2 % | -8.2 %, -3.3 % |
| A 420 | -3.3 %, -3.6 % | -18.8 %, -8.1 % |
| F 420, faded | +10.6 %, -16.5 % | -14.9 %, -16.5 % |
| A 240, faded | +6.8 %, -0.2 % | -9.7 %, -5.4 % |
| mean | +5.5 %, -8.6 % | -14.1 %, -11.7 % |

Rate against the one asked for, VMAF and SSIM on clips of a minute. The film is Sintel from 300
seconds in, the opening Sintel from 100 and the animation Big Buck Bunny from 120:

| Clip | kbit/s | Before | Now | libx265 |
|---|---:|---|---|---|
| film, 1280x544 | 1,000 | +0.2 %, 96.24, 19.03 | +0.2 %, 97.04, 19.08 | +0.5 %, 95.86, 18.46 |
| film, 1280x544 | 2,500 | -0.2 %, 98.73, 21.47 | -0.2 %, 98.99, 21.51 | 0.0 %, 98.74, 21.16 |
| opening, 1280x544 | 400 | -5.2 %, 88.07, 17.38 | -4.6 %, 89.96, 17.52 | -3.5 %, 89.33, 17.43 |
| opening, 1280x544 | 800 | -5.3 %, 92.70, 19.39 | -4.5 %, 93.87, 19.49 | -4.4 %, 93.41, 19.35 |
| animation, 640x360 | 250 | +2.0 %, 90.69, 17.23 | +1.8 %, 92.23, 17.37 | +1.9 %, 91.21, 17.03 |
| animation, 640x360 | 500 | +1.3 %, 94.92, 20.23 | +1.3 %, 95.83, 20.49 | +0.7 %, 95.35, 20.09 |
| film, 1920x816 | 2,000 | +0.1 %, 96.96, 20.13 | 0.0 %, 97.53, 20.15 | +0.1 %, 96.77, 19.64 |
| film, 1920x816 | 4,000 | -0.1 %, 98.65, 21.84 | -0.2 %, 98.94, 21.83 | -0.1 %, 98.63, 21.48 |
| film, 1920x816 | 8,000 | -0.1 %, 99.30, 23.62 | -0.4 %, 99.46, 23.64 | -0.2 %, 99.29, 23.27 |

At the bits it spends none of those minutes has less SSIM than before by more than 0.01 dB, reading
the old encoder's straight between its rates. Of the 76 points of the nineteen excerpts four do by
more than 0.05: F 420 at 0.6 and 1.2 Mbit/s by 0.09, A 300 at 0.25 by 0.13 and F 420 faded at 0.6 by
0.06. VMAF is 0.6 to 2.0 higher on those four, and higher on every point.

## Where the loss was

Not in the rate control. At constant quantisers, with no rate to hold, the gap by VMAF was the same,
and a stream at a constant quality didn't have it. Of what only that mode did, one tool closed the
gap: levels chosen by what they cost against what they mend, with a sign hidden in each group. It
takes 14 to 16 % off the bits by VMAF and 1 to 3 by SSIM. Weighted prediction, vectors to half a
sample in the look ahead and care with units of 64 came with it for little time.

## Blocks past a picture's bits

A picture that runs out of its bits codes its last blocks without levels. That such a block had
none was taken to say it was predicted well, so the best neighbour's vector was used for all 64
samples, however wrong. In one picture of A 330 a dark square stood in a bright sky. Its vectors are
searched for and its quarters tried now. Neither metric's mean had shown it. The mean squared error
of the worst 64x64 block of any picture does:

| Excerpt, kbit/s | Before | Now | libx265 |
|---|---:|---:|---:|
| A 330, 500 | 3,291 | 498 | 28 |
| F 150, 1,200 | 831 | 206 | 24 |
| A 60, 500 | 184 | 27 | 19 |
| F 420, 1,200 | 41 | 10 | 5 |

The worst that are left are in a picture or two after a scene cut, and libx265 is better there.

## Fades to black

Thirty seconds, 1276x544, ending in a fade to black of three seconds, as in the page before. Rate,
VMAF and SSIM:

| Clip | kbit/s | Before | Now | libx265 |
|---|---:|---|---|---|
| another, 8 bits | 500 | -7.8 %, 91.51, 19.72 | -7.8 %, 92.41, 19.76 | -2.6 %, 91.78, 19.45 |
| another, 8 bits | 1,500 | -8.2 %, 95.41, 22.20 | -8.3 %, 96.01, 22.34 | -5.0 %, 95.68, 22.03 |
| another, 8 bits | 3,000 | -8.2 %, 96.76, 23.71 | -8.2 %, 97.21, 23.88 | -6.3 %, 96.91, 23.58 |
| the same at 8 bits | 500 | -7.1 %, 91.36, 20.90 | -7.3 %, 92.31, 20.99 | -4.8 %, 91.54, 20.68 |
| the same at 8 bits | 1,500 | -7.4 %, 94.88, 22.95 | -8.6 %, 95.65, 23.13 | -6.0 %, 95.23, 22.88 |
| the same at 8 bits | 3,000 | -7.4 %, 96.16, 24.18 | -7.8 %, 96.76, 24.31 | -6.5 %, 96.48, 24.15 |
| HDR10 | 500 | -8.0 %, 92.91, 23.83 | -8.2 %, 93.46, 23.89 | -9.0 %, 92.78, 23.44 |
| HDR10 | 1,500 | -9.4 %, 96.30, 27.80 | -9.7 %, 96.71, 27.98 | -10.8 %, 96.46, 27.79 |
| HDR10 | 3,000 | -8.0 %, 97.41, 30.45 | -8.1 %, 97.66, 30.63 | -13.4 %, 97.54, 30.60 |

Black takes next to no bits at any quantiser. The rest could only be spent before the fade, and the
buffer lets two seconds of it be saved up at most. Five ways to spend a full buffer earlier brought
fades to 6.2 % under at best, for worse hard clips. No filler is written to reach the number.

## Made clips

Ten seconds at 640x360. Rate, VMAF and SSIM:

| Clip | kbit/s | Before | Now | libx265 |
|---|---:|---|---|---|
| a hard cut | 300 | +7.8 %, 83.91, 16.43 | +9.4 %, 84.78, 16.41 | +2.1 %, 82.14, 15.80 |
| a hard cut | 600 | +10.0 %, 89.32, 18.45 | +10.8 %, 90.45, 18.54 | +5.3 %, 89.32, 18.10 |
| a hard cut | 1,200 | +9.9 %, 94.27, 21.28 | +10.9 %, 95.21, 21.37 | +4.9 %, 94.28, 21.01 |
| a fade to black | 300 | -21.9 %, 94.15, 19.18 | -24.3 %, 94.59, 19.33 | -20.3 %, 93.06, 18.62 |
| a fade to black | 600 | -23.5 %, 97.02, 22.65 | -24.4 %, 97.42, 22.93 | -21.8 %, 96.85, 22.37 |
| a fade to black | 1,200 | -22.5 %, 98.90, 29.11 | -22.9 %, 99.06, 29.21 | -21.5 %, 98.84, 28.59 |
| noise | 300 | +10.8 %, 46.60, 1.00 | +9.8 %, 52.58, 1.07 | +1.0 %, 44.20, 1.02 |
| noise | 600 | +7.9 %, 48.86, 1.13 | +11.1 %, 54.32, 1.25 | +0.6 %, 46.45, 1.14 |
| noise | 1,200 | +11.7 %, 50.06, 1.43 | +8.5 %, 56.92, 1.58 | +0.8 %, 48.07, 1.40 |

Black is the same bytes. The hard cut is a point farther over its rate than before, and at 0.3
Mbit/s 0.06 dB behind at the same bits, with 0.75 more VMAF. The buffer is never under 20 % full on
the clips in this table and the ones before it, but for the opening, the animation, A 30 and A 300:
12 to 14 % at the least.

## Other buffers

**Cap at 1.5 times the rate, buffer of two seconds of the cap.** Short clips can pass their rate
there, as they end before the control has evened it out. Over the eleven excerpts at four rates
Pieria is 5.2 % from the rate on average and libx265 11.1, but at 11 of the 44 points Pieria is the
farther one, over as well as under. Two are worth naming:

| Clip | Before | Now | libx265 |
|---|---:|---:|---:|
| F 150, 3 Mbit/s | +11.3 % | +12.9 % | -0.3 % |
| F 700, 1920x816, 96 pictures, 5 Mbit/s | +4.8 % | +5.5 % | -15.7 % |

F 150 has a scene cut in its last half second, and is over by up to 26 % at 0.6 Mbit/s, where
libx265 is over by 6. The other is nearer its rate than libx265. In bits at the same quality the
eleven are 21.1 % ahead of libx265 by VMAF and 10.9 by SSIM, F 150 by itself 28.2 ahead and 4.7
behind.

**Cap at twice the rate, buffer of four seconds,** as `pieria transcode` has it when not told
otherwise. On twelve clips, made and long ones among them, the buffer is never under 48 % full,
where it was never under 44. Pieria takes 21 % fewer bits than libx265 by VMAF and 9 by SSIM.

**Buffer of one second.** Pieria is under empty on the animation, by up to 20 %, and on A 60 at 0.25
Mbit/s by 5, where it was by 21 and 12. libx265 is by up to 15 and 19. On the opening at 0.6 Mbit/s
one picture in 1,440 now takes it 3 % under, where 4 % was left before. libx265 goes 6 % under
there. With this buffer Pieria is behind libx265 on six of the twelve clips by SSIM, as it was, and
on four by VMAF.

## Time and memory

x86-64, 4 cores, SSE4.2 and no AVX, glibc builds, the machine reserved, a load average under 1
before each group, 4 threads, the two programs in turn. Medians:

| Clip | Mbit/s | Before | Now | libx265 | Now against libx265 |
|---|---:|---:|---:|---:|---:|
| 10 s of film, 1280x544 | 1 | | 9.12 s, 48 MiB | 12.34 s, 266 MiB | 0.74 x |
| the same | 2.5 | | 13.11 s, 48 MiB | 15.14 s, 263 MiB | 0.87 x |
| the minute of film, 1280x544 | 2.5 | | 78.0 s, 52 MiB | 81.7 s, 278 MiB | 0.96 x |
| 4 s of film, 1920x816 | 2 | | 6.31 s, 95 MiB | 8.88 s, 420 MiB | 0.71 x |
| the same | 4 | 9.39 s, 94 MiB | 8.65 s, 92 MiB | 10.70 s, 418 MiB | 0.81 x |
| the same | 8 | 13.36 s, 95 MiB | 12.45 s, 96 MiB | 12.51 s, 416 MiB | 1.00 x |

Five runs of each but four of the minute. The figures before are of three runs, in an earlier
session. There is no room left at 1920x816 and 8 Mbit/s. Builds that do the same work differ by 1 or
2 % there, by how the compiler lays them out.

In instructions on aarch64 the points of the first five tables and the made clips take 7 % fewer
than before on the mean. Some take more: up to 16 % at the lowest rates, and up to 69 % on the
noise.

## Tried and left out

`docs/decisions/hevc-cpu-encoder.md` has these with their numbers: a longer look ahead with the
buffer played through, spending a full buffer ahead of easy pictures, a smaller least cost for P
pictures, five merge candidates, a vector for each unit of 8, dead zones in place of chosen levels,
and levels chosen only once a block's way is.

## Checks

- Constant quantisers and constant qualities, capped and not, give the same bytes as before: 21
  streams.
- 35 streams of 8 and 10 bits at each of two caps decode in ffmpeg to the encoder's own pictures,
  and are the same bytes on 1, 2 and 7 threads. Six of film decode to them in `pieria-hevc`.
