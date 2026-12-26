# H.264 encoding on the processor, quality on films, 2026-12-26

`pieria-h264enc` against libx264's veryfast preset by SSIM of luma and by VMAF. The version of
`2026-12-26-h264-cpu-encoder-films.md` before it needed about a fifth more bits than libx264 on films
at the same SSIM. It now needs a fifth fewer than it did, for 0 to 6 % more processor time on films
and 10 to 12 % more on one of three synthetic clips.

On the films it was tuned with that is 3 % fewer than libx264. On scenes kept aside until the end it
gained as much, but still takes 5 to 17 % more than libx264 by SSIM.

## Method

**Clips.** E is Sintel and F is Big Buck Bunny (Blender Foundation, CC BY 3.0) from 60 s in, 480
pictures at 24/s, as on that page; F at 360 lines is the size of its file. G is 480 pictures of
Sintel from 400 s in, without its black bars. B to D are the clips of `bench/h264_speed.py`, 210
pictures. H, from Sintel, and J, from Big Buck Bunny, are other scenes. They were encoded once, when
nothing was left to change.

**Commands.** The host app's: a rate that is also the cap, a buffer of two seconds, a key picture
every six seconds. Films have 1.5 to 4.5 Mbit/s at 720 lines, 3 to 9 at 1080 and 0.5 to 1.5 at
360, B to D 3 to 7 and 6 to 14, four rates each. BD-rates are over the qualities both reach.

## Quality

BD-rate, less is better:

| Job | Against before: SSIM, VMAF | Against libx264: SSIM, VMAF |
|---|---|---|
| E, 720 | −22.0, −16.6 % | −1.5, −28.4 % |
| F, 720 | −19.8, −15.5 % | −8.2, −6.8 % |
| G, 720 | −20.5, −20.2 % | +0.6, −34.0 % |
| F, 360 | −14.7, −13.2 % | +1.1, −13.6 % |
| E, 1080 | −21.2, −15.2 % | −0.1, −31.2 % |
| F, 1080 | −21.8, −16.1 % | −8.6, −21.9 % |
| B, 720 | −5.5, −15.6 % | −13.5, −22.2 % |
| C, 720 | −3.4, −7.3 % | −10.7, −28.3 % |
| D, 720 | −6.8, −14.3 % | −23.0, −26.7 % |
| B, 1080 | −5.4, −15.1 % | −12.2, −21.8 % |
| C, 1080 | −2.7, −6.5 % | −20.6, −23.4 % |
| D, 1080 | −4.1, −10.3 % | −27.5, −27.0 % |
| H, 720 (kept aside) | −16.7, −16.5 % | +12.2, −1.1 % |
| H, 1080 (kept aside) | −19.8, −22.5 % | +4.9, −8.1 % |
| J, 360 (kept aside) | −22.6, −17.9 % | +17.1, +6.0 % |

No job is worse than before by either measure. At constant quantisers, without rate control, D at
720 lines takes 2.3 % more bits than before by SSIM and 2.9 % fewer by VMAF, and the other six jobs
tried take 2 to 17 % fewer by both.

**Where the scenes kept aside lose.** About half of it is how bits are shared among scenes. Against
libx264 at a constant quality (`-crf`), our constant quantisers take 5.5 % more bits by SSIM for H at
720 lines and 11.7 % more for J. At a rate our streams take 9.1 and 9.7 % more than at our own
constant quantisers, and libx264's 3.0 and 4.1 % more than at its constant quality. Against libx264
at a constant quantiser (`-qp`), which turns off the quantisers it adapts within a picture, H is
level and J takes 12 % fewer.

## What was kept

Each on top of the ones above it, the mean change of bits by SSIM and by VMAF:

| | E, F and G (720, 360, 720) | B to D (720) |
|---|---|---|
| 8x8 intra blocks tried in P and B pictures too | −5.8, −5.7 % | not taken apart |
| B pictures counted for three tenths of a P picture, and a run up to a quarter dearer taken | −6.1, −3.8 % | not taken apart |
| Inter levels kept from two thirds of a step on, not five sixths | −1.5, −5.8 % | −3.0, −11.2 % |
| Quantisers of the scenes before count for a new one | −1.4, −0.5 % | −0.1, −1.8 % |
| Quality for what later pictures are predicted from | −2.4, −0.7 % | −2.6, −1.0 % |

The first two gained most on films and little on the clips, which is why they had been left out.
The last needs no search: it follows the vectors the look ahead already has.

## Time

Processor time and wall time against libx264's on x86-64 with 4 cores, before and now, the mean of
four builds with functions aligned to 16, 32, 64 and 128 bytes. Between versions that differ in
nothing that should matter this mean still moved by 1 to 1.5 %.

| Job | Processor time | Wall time | Processor time, change |
|---|---|---|---:|
| E, 720 | 0.81, 0.83 x | 0.78, 0.80 x | +2.3 % |
| F, 720 | 1.06, 1.09 x | 1.00, 1.02 x | +2.7 % |
| G, 720 | 0.69, 0.73 x | 0.63, 0.67 x | +5.8 % |
| F, 360 | 1.04, 1.06 x | 0.89, 0.94 x | +2.4 % |
| E, 1080 | 0.78, 0.80 x | 0.74, 0.77 x | +2.8 % |
| F, 1080 | 0.90, 0.92 x | 0.86, 0.88 x | +2.6 % |
| B, 720 | 0.94, 0.95 x | 0.84, 0.86 x | +1.0 % |
| C, 720 | 0.82, 0.92 x | 0.77, 0.86 x | +12.0 % |
| D, 720 | 1.02, 1.03 x | 0.86, 0.86 x | +1.4 % |
| B, 1080 | 0.90, 0.89 x | 0.82, 0.81 x | −0.7 % |
| C, 1080 | 0.81, 0.89 x | 0.77, 0.83 x | +10.0 % |
| D, 1080 | 1.01, 1.04 x | 0.84, 0.85 x | +2.7 % |
| H, 720 (kept aside) | 0.90, 0.91 x | 0.86, 0.86 x | +0.4 % |
| H, 1080 (kept aside) | 0.78, 0.80 x | 0.76, 0.77 x | +1.5 % |
| J, 360 (kept aside) | 1.13, 1.15 x | 0.96, 0.99 x | +1.0 % |

Films take 0.4 to 2.8 % more processor time than before, but for G with 5.8 %. C takes 10 to 12 %
more, and the other clips at most 2.7 %. On aarch64, where nothing else was timed as the machine was
busy, the instructions executed are 0.4 to 1 % fewer on E and F, 3 % more on G and 8 % more on C.

The 8x8 intra blocks first added 7 to 13 % to the time. What brought that down:

- **Intra before smaller partitions.** Where these were tried in P pictures of films, intra won in
  66 to 88 % of the cases all the same. Now they are only tried where intra doesn't win by an
  eighth: 2 to 3 % fewer instructions, and no more bits.
- **A trial ends as soon as it has lost,** counting the least the blocks to come can cost, before the
  block that loses it is coded. Same bytes.
- **Vector code for the 8x8 inverse transform,** 70 to 20 ns a block on aarch64; scaling with 16-bit
  factors, which plain x86-64 can multiply in vectors; and each directional mode as a copy of a
  line of means. Same bytes.
- **Of two half or quarter samples on opposite sides,** the second is left out if the first is
  better: 1 % fewer instructions for less than 0.1 % of bits by SSIM and 0.2 % by VMAF.
- **No 8x8 trial under 128 λ:** 1 % for 0.2 % of bits.

Peak memory on aarch64 with four threads went from 49.7 to 49.1 MiB for E at 720 lines and from
108.0 to 104.9 MiB at 1080.

## What was not

The mean change of bits by SSIM and VMAF on films, unless it says otherwise:

| | |
|---|---|
| A trial given up by the 16x16 mode's cost, or by its first blocks' | +0.7 to +5.2 % by SSIM, more the more time it saved |
| Only the three modes with the least plain differences measured in full | +0.4, +0.2 %, and no time saved that could be measured |
| No 4x4 blocks in key pictures | +1.6 % by SSIM |
| 8x8 blocks not tried in B pictures | +1.9, +1.2 % |
| Smaller partitions from 288 λ on, now that intra goes first | −0.6, +0.2 %, for 1 to 4 % more instructions |
| Propagation by the three steps a doubling that its model has | worse than two for pictures and one for macroblocks |
| Bits shared among scenes without a bound | D 12 % worse |
| Stronger or weaker deblocking, a smaller dead zone for chroma, detail counted for more or less | gained by one measure what they lost by the other, or nothing |

## The buffer

20,000 random clips from 128x96 to 256x176, of still, moving, noisy, flickering and flat scenes with
8 to 174 bits a macroblock and buffers down to three pictures, went through this encoder or its
last steps. No picture came late. Of 14,000 of them through the version before, one did.
