# H.265 encoding on the processor: where a rate's quality was lost, 2026-12-28

`pieria-hevcenc` held to a bit rate, before and after it learnt to look ahead of every picture,
got settings of its own in the shared rate control and coded pictures and blocks by what later
ones owe them. Before is the encoder of `2026-12-28-hevc-cpu-encoder-joined.md`, and the
command for libx265 `veryfast` and the buffer model are those of
`2026-12-28-hevc-cpu-encoder-rate.md`: the target is also the most a decoder takes in, with a
buffer of two seconds and a key picture forced every six.

On the minute of film it now has more SSIM than libx265 `veryfast` at every rate measured, by
0.24 to 0.52 dB, at the rate asked for. On two harder clips at 0.25 to 0.8 Mbit/s it is 0.07 to
0.19 dB behind. Decibels here are of 1 − SSIM.

## Results

aarch64, 16 cores, Pieria on 4 threads and libx265 on its own choice, so wall times aren't
compared. Processor times are from a machine with other work on it. The minute of film is
Sintel (Blender Foundation, CC BY 3.0) from 300 seconds in, the opening is Sintel from 100
seconds in, and the animation is Big Buck Bunny (Blender Foundation, CC BY 3.0) from 120, each
1440 pictures.

| Clip and rate | Encoder | Rate | Buffer's least | SSIM all | dB | Processor, memory |
|---|---|---:|---:|---:|---:|---|
| film, 1280x544, 1 Mbit/s | before | -7.3 % | 27 % | 0.98301 | 17.70 | |
| | now | +0.2 % | 36 % | 0.98734 | 18.98 | 88 s, 88 MiB |
| | libx265 | +0.5 % | 33 % | 0.98574 | 18.46 | 62 s, 504 MiB |
| film, 1280x544, 2.5 Mbit/s | before | -2.2 % | 30 % | 0.99183 | 20.88 | |
| | now | -0.1 % | 43 % | 0.99275 | 21.40 | 141 s, 84 MiB |
| | libx265 | +0.0 % | 44 % | 0.99234 | 21.16 | 80 s, 511 MiB |
| film, 1920x816, 2 Mbit/s | before | -7.1 % | 30 % | 0.98799 | 19.21 | |
| | now | +0.1 % | 30 % | 0.99017 | 20.07 | 192 s, 174 MiB |
| | libx265 | +0.1 % | 41 % | 0.98915 | 19.64 | 166 s, 675 MiB |
| film, 1920x816, 4 Mbit/s | before | -3.4 % | 29 % | 0.99244 | 21.21 | |
| | now | -0.0 % | 35 % | 0.99332 | 21.75 | 279 s, 170 MiB |
| | libx265 | -0.1 % | 46 % | 0.99289 | 21.48 | 191 s, 672 MiB |
| film, 1920x816, 8 Mbit/s | before | -2.5 % | 27 % | 0.99498 | 22.99 | |
| | now | -1.0 % | 35 % | 0.99555 | 23.51 | 386 s, 166 MiB |
| | libx265 | -0.2 % | 51 % | 0.99529 | 23.27 | 225 s, 663 MiB |
| opening, 1280x544, 0.4 Mbit/s | before | -30.1 % | 34 % | | 15.98 | |
| | now | -4.6 % | 15 % | 0.98140 | 17.30 | 43 s, 82 MiB |
| | libx265 | -3.4 % | 10 % | | 17.43 | |
| opening, 1280x544, 0.8 Mbit/s | before | -23.1 % | 32 % | | 17.61 | |
| | now | -5.1 % | 20 % | 0.98822 | 19.29 | 60 s, 85 MiB |
| | libx265 | -4.2 % | 22 % | | 19.36 | |
| animation, 640x360, 0.25 Mbit/s | before | -18.8 % | 32 % | | 13.15 | |
| | now | +2.1 % | 10 % | 0.97964 | 16.91 | 15 s, 41 MiB |
| | libx265 | +1.9 % | -9 % | | 17.00 | |
| animation, 640x360, 0.5 Mbit/s | before | -14.5 % | 26 % | | 15.05 | |
| | now | +1.4 % | 23 % | 0.98971 | 19.88 | 20 s, 38 MiB |
| | libx265 | +0.8 % | 13 % | | 20.07 | |

Ten seconds at 640x360 and 600 kbit/s:

| Clip | Before: rate, buffer's least, SSIM | Now |
|---|---|---|
| a hard cut between two made scenes | +13.6 %, 18 %, 0.98166 | +8.7 %, 43 %, 0.98478 |
| a made scene fading to black | -21.6 %, 45 %, 0.99342 | -25.1 %, 63 %, 0.99325 |
| black | 90 % | 90 % |
| noise | +15.1 %, 12 %, 0.22719 | +8.0 %, 33 %, 0.22545 |

In the noise eleven pictures passed what they may take, by up to 30 %, and none does now. On the
animation at 0.25 Mbit/s five of 1440 do, by up to 20 %.

At a constant quantiser the streams are the same bytes, for 1.1 % more instructions, as the look
ahead now sums each block's detail there too.

## Where the loss was

Measured on the minute of film at 1280x544 before the tools of the joined page. "Behind" is
against the same encoder's constant quantisers at the bits actually spent. A rate was 0.78 dB
behind at 1 Mbit/s and 0.41 at 2.5, where libx265's were 0.10 behind and 0.09 ahead.

| Cause | 1 Mbit/s | 2.5 Mbit/s |
|---|---:|---:|
| key pictures given a quantiser with nothing known after them | 0.76 dB | 0.21 dB |
| the runs before a key picture, with one to three pictures known | 0.03 | 0.02 |
| holding pictures to their bits while they are coded | 0.13 | 0.17 |

The first is one fault: the control took the bits of a lone key picture for those of all the
pictures in the seconds to come, found that none would do, and went to quantiser 51, from which
it came back by a step and a half a picture.

What didn't lose anything: with quantisers fixed for each role, scene cuts gained 0.05 dB, the
control's steps between roles 0.09 and 0.07, and the finer blocks there were 0.08 and 0.06.

On the opening and the animation two more came up. A key picture seen ahead was counted once for
each picture known, which sent the pictures before it to the coarsest quantiser too: a second
of the opening went from 82 to 27 thousandths of lost SSIM once it counted once and a key
picture of a nearly black scene, whose cost is next to nothing, was taken to cost something. And
with every picture in work taken to go as wrong as it may, the ones after a cut were held to a
few thousand bits.

## Step by step

In dB, each with those above it, before the tools of the joined page:

| Step | Film 1 Mbit/s | Film 2.5 | Opening 0.4 | Opening 0.8 | Animation 0.25 | Animation 0.5 |
|---|---:|---:|---:|---:|---:|---:|
| before | 17.59 | 20.59 | 15.67 | 17.57 | 13.02 | 14.89 |
| looking ahead of every picture, the control's settings, bits shared by cost | 18.64 | 21.08 | 16.95 | 18.90 | 16.60 | 19.52 |
| pictures and blocks by what later ones owe them, and by detail | 18.69 | | 17.01 | 18.99 | 16.74 | 19.66 |

With those tools, an eighth of a picture's worth of the control's estimate counting with the
blocks coded left the buffer 10 % at the least on the animation at 0.25 Mbit/s, where it had run
1 % empty, and the SSIM as it was.

## Tried and left out

- Pictures allowed to take more than their share in their first rows: SSIM went down.
- A picture's quantiser made coarser at once where the model has it near what it may take,
  instead of blocks held later: 0.6 to 0.9 dB less on the animation at 0.25 Mbit/s.
- What a role's pictures cost learnt over the whole stream, for scenes nothing is known of yet:
  no gain.
- A key picture that waits for the sizes of all pictures before it: 0.03 dB on average, for
  threads that wait.
- The quantiser going finer by at most half a step a picture: 0.35 to 0.6 dB less on the opening.
- One step a doubling instead of two for what later pictures owe a whole picture: 0.1 to 0.3 dB
  less on the animation. Detail at 0.6 steps a doubling with up to four either way: no better.
- Seven tenths counted, and not half, of what the pictures in work may take past the model, but
  for the one that may take the most: 0.15 dB less on the animation.
