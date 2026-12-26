# H.264 encoding on the processor with quantisers that follow the detail, 2026-12-26

`pieria-h264enc` with a quantiser of its own for each macroblock, finer where the picture is smooth
and coarser where it is busy (`docs/decisions/h264-cpu-encoder.md`), against the version of
`2026-12-25-h264-cpu-encoder-speed.md` before it. Clips, commands and machines are those of that
page: the host app's command, 210 pictures, 10 Mbit/s for 1080 lines and 5 for 720.

## How many steps

BD-rate by SSIM of luma against libx264's veryfast preset, less is better, by the steps taken for
each doubling of a macroblock's variance, at most 3 either way, with the encoder as it then was:

| Steps | 1080: B, C, D | 720: B, C, D |
|---|---|---|
| 0.3 | −4.5, −14.7, −22.7 % | +4.7, −7.8, 0.0 % |
| 0.6 | −8.0, −15.9, −23.7 % | +1.9, −8.5, −1.0 % |
| 0.9: chosen | −10.6, −15.9, −22.8 % | −0.1, −8.8, −5.2 % |
| 1.3 | −13.5, −12.9, −24.8 % | −1.5, −7.9, −11.0 % |
| 1.8 | −14.2, −6.7, −23.3 % | −2.3, −4.8, −9.2 % |

More than 0.9 gains on B and D what it loses on C.

## Quality

BD-rate against libx264's veryfast preset, before and now:

| Job | SSIM, luma | SSIM, all planes | VMAF |
|---|---|---|---|
| B, 1080 | −1.5, −12.0 % | +11.0, −3.9 % | −6.2, −13.6 % |
| C, 1080 | −12.5, −21.0 % | −9.0, −16.9 % | −7.3, −9.1 % |
| D, 1080 | −20.4, −27.6 % | −6.4, −14.1 % | −11.2, −13.9 % |
| B, 720 | +7.0, −3.6 % | +11.9, −1.6 % | −0.9, −5.7 % |
| C, 720 | −6.9, −16.3 % | −6.3, −16.9 % | −12.5, −18.1 % |
| D, 720 | −2.4, −15.6 % | +3.0, −10.0 % | −11.8, −12.6 % |

All six now take fewer bits than libx264 by each of the three. Clip A, a still scene, loses some of
its lead: by SSIM of luma from 55 to 46 % at 1080 lines and from 38 to 23 % at 720, by VMAF from 32
to 24 % and from 56 to 48 %.

What the rest of a picture will take has to be told from what holding back added to the macroblocks
done, not from how far each is from the picture's quantiser. Counted the second way, busy
macroblocks made the rest look dear, and C at 1080 lines lost 5 points by SSIM and 4 by VMAF.

## Time

Input that is already scaled, x86-64 with 4 cores and no AVX, the machine reserved, the fastest of
three runs, the versions in turn:

| Job | Before | Now | libx264 | Against libx264: before, now |
|---|---|---|---|---:|
| B, 1080 | 3.45 s, 13.5 s | 3.69 s, 14.5 s | 3.98 s, 14.1 s | 0.87, 0.93 x |
| C, 1080 | 3.81 s, 15.0 s | 4.02 s, 15.7 s | 4.81 s, 18.0 s | 0.79, 0.84 x |
| D, 1080 | 3.24 s, 12.7 s | 3.30 s, 12.9 s | 3.33 s, 11.3 s | 0.98, 0.99 x |
| B, 720 | 1.77 s, 7.0 s | 1.87 s, 7.3 s | 1.96 s, 7.0 s | 0.90, 0.95 x |
| C, 720 | 1.83 s, 7.1 s | 1.89 s, 7.4 s | 2.19 s, 8.1 s | 0.83, 0.86 x |
| D, 720 | 1.72 s, 6.7 s | 1.78 s, 7.0 s | 1.77 s, 5.8 s | 0.97, 1.00 x |

Each is wall time, then processor time. D has no margin left: where the compiler puts the code
moves these times by up to 5 %. aarch64 wasn't timed, as the machine was busy.

Tried for time and left out: the brief whole-sample step in every picture, 2 % less time than in B
pictures alone, but it misses a move that a test holds; partitions in unreferenced B pictures only
where the whole macroblock leaves twice as much, nothing beside that; and no steps of their own for
macroblocks of unreferenced B pictures, with which C lost 6 and 7 points by VMAF.
