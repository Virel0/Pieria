# H.264 encoding on the processor, bits among scenes, 2026-12-26

How `pieria-h264enc` shares bits among the pictures of a stream at a bit rate, against the version of
`2026-12-26-h264-cpu-encoder-quality.md` before it and against libx264's veryfast preset. Films take
1 to 8 % fewer bits than before at the same SSIM. Two of the three synthetic clips take 1 and 4 %
more by SSIM at 720 lines, and one of them also by VMAF.

## Where the bits went

At a rate, H and J took 9.1 and 9.7 % more bits than at our own constant quantisers, where libx264
loses 3.0 and 4.1 % between its constant quality and a rate. Compared picture by picture with a run
at a constant quantiser of the same size:

- On H about four fifths of the difference to libx264's loss was in the first two seconds, which were
  coded too coarse, as nothing was known of the stream yet.
- On J it was where new scenes begin. Each was coded as if it went on for the six seconds the rate is
  met in, so a hard one was coarser than the rest and an easy one finer.
- The cap wasn't the cause: without it they still took 9.0 and 4.2 % more.

## Method

Clips, commands and rates are those of the page before. K is a scene of Sintel from 150 s in, at 720
lines and without its black bars. The rule was not chosen by it: K was coded when the rule was done,
and again after one bound that did almost nothing was dropped, with the same result. The rule was chosen with a model of the encoder's sizes on E to J, B to D
and 30 other scenes of both films, and measured with the encoder.

## Quality

BD-rate, less is better, and the average rate over the whole clip as a share of the target, the mean
of four targets:

| Job | Against before: SSIM, VMAF | Against libx264: SSIM, VMAF | Rate: before, now, libx264 |
|---|---|---|---|
| E, 720 | −3.3, −0.3 % | −5.1, −28.1 % | 0.95, 0.86, 0.96 |
| F, 720 | −5.6, −5.1 % | −13.7, −11.7 % | 1.04, 0.97, 1.01 |
| G, 720 | −1.3, +0.1 % | −1.3, −33.6 % | 1.00, 0.91, 1.00 |
| F, 360 | −1.3, −1.2 % | −0.3, −14.7 % | 1.04, 1.01, 1.02 |
| E, 1080 | −4.6, −0.5 % | −5.3, −30.8 % | 0.95, 0.82, 0.96 |
| F, 1080 | −8.2, −10.2 % | −16.6, −30.3 % | 1.03, 0.92, 0.99 |
| H, 720 | −4.5, −3.3 % | +7.0, −4.5 % | 0.93, 0.92, 0.95 |
| H, 1080 | −2.8, −1.7 % | +2.0, −9.6 % | 0.96, 0.95, 1.01 |
| J, 360 | −3.5, −3.3 % | +13.1, +2.6 % | 1.01, 1.01, 1.01 |
| K, 720 (kept aside) | −6.7, −3.1 % | +8.8, −13.4 % | 1.03, 0.99, 0.93 |
| B, 720 | +1.1, +1.6 % | −12.4, −20.6 % | 1.06, 1.13, 1.07 |
| C, 720 | +3.7, −2.4 % | −11.6, −28.4 % | 1.04, 0.99, 1.02 |
| D, 720 | −1.5, −1.4 % | −25.4, −27.8 % | 1.00, 0.93, 0.93 |
| B, 1080 | +0.1, +0.8 % | −12.1, −21.0 % | 1.06, 1.12, 1.08 |
| C, 1080 | −0.3, −1.2 % | −26.8, −22.5 % | 0.99, 0.95, 1.02 |
| D, 1080 | −3.6, −3.5 % | −31.5, −29.4 % | 1.03, 0.95, 0.93 |

- **The gains aren't more bits spent.** Every film spends as much as before or less. E and G spend 9
  to 15 % less than libx264, which leaves quality unused that the target would allow. Shares above 1
  are what the buffer holds at the start, spent over 7 to 20 seconds.
- **B is worse.** It gets harder all along, so what is spent early on is missed at the end.
- **C's SSIM is at its floor.** It is grain, and SSIM differs by less than 0.0001 between versions.
  VMAF finds it better.

Against our own constant quantisers, by SSIM:

| | H, 720 | J, 360 | H, 1080 | E, 720 | G, 720 | F, 720 | F, 360 |
|---|---:|---:|---:|---:|---:|---:|---:|
| Before | +9.1 % | +9.7 % | +11.4 % | +7.9 % | +5.6 % | +15.8 % | +24.2 % |
| Now | +4.3 % | +6.2 % | +8.3 % | +4.2 % | +4.6 % | +9.4 % | +23.0 % |
| libx264, against `-crf` | +3.0 % | +4.1 % | +13.5 % | +9.1 % | +5.8 % | +20.0 % | +33.7 % |

J against B is a trade: the more the stream counts at the start, the better J does and the worse the
films spend their rate, and no setting tried gave both.

## Easy for long, then hard

Three easy scenes and then the hardest of the 30, 80 seconds at 360 lines and 0.5 to 1.5 Mbit/s:

| | Sintel | Big Buck Bunny |
|---|---|---|
| Against before, by SSIM | −3.3 % | −3.1 % |
| Against libx264, by SSIM | +5.5 % | +9.4 % |
| Rate at each target: now | 0.95 to 0.97 | 0.91 to 0.96 |
| Rate at each target: libx264 | 0.97 to 0.98 | 0.97 to 0.98 |
| Least left in the buffer | 0.21 | 0.27 |

## Time and memory

Processor time against libx264's on x86-64 with 4 cores, the mean of four builds with functions
aligned to 16, 32, 64 and 128 bytes. The first column is one program that shares bits either way, so
all its code is in the same place. The second compares the two versions as built, each with its own
four layouts:

| Job, 720 lines unless said | Before, now, one program | Change | Change as built |
|---|---|---:|---:|
| E | 0.82, 0.80 x | −2.3 % | −0.4 % |
| F | 1.07, 1.05 x | −1.9 % | +0.6 % |
| G | 0.72, 0.71 x | −2.4 % | −0.3 % |
| H | 0.88, 0.88 x | 0.0 % | +2.5 % |
| F, 360 | 1.04, 1.04 x | −0.2 % | +2.3 % |
| J, 360 | 1.09, 1.09 x | −0.4 % | +3.2 % |
| B | 0.92, 0.95 x | +2.3 % | +4.1 % |
| C | 0.91, 0.90 x | −1.8 % | +1.1 % |
| D | 1.01, 1.01 x | 0.0 % | +2.3 % |

The rule itself costs films nothing, and B the time for the bits it has more. The builds differ by
about 2 % more, the same again in repeated runs, though on aarch64 the new version executes 0.3 to
2.7 % fewer instructions on the six films. That leaves where the compiler put the functions, which
four layouts don't quite average out.

Peak memory on aarch64 with four threads, the mean of three runs, went from 50.8 to 50.5 MiB for E
at 720 lines, from 110.9 to 108.6 at 1080, and from 16.1 to 15.8 for J.

## The buffer

10,000 random clips from 128x96 to 256x176, made as on the page before, went through this version. No
picture came late.
