# H.264 encoding on the processor, on films, 2026-12-26

`pieria-h264enc` alone, on two public films at the rates the host app uses for them, against
libx264's veryfast preset. The benchmark's synthetic clips at 5 and 10 Mbit/s are denser and hid
what `transcode` showed on films: more processor time than libx264.

The encoder now takes 7 to 12 % less processor time than the version of
`2026-12-26-h264-cpu-encoder-even.md` and writes the same bytes. The aim was 0.9 of libx264's on
films. Sintel meets it, Big Buck Bunny at 1080 lines is at 0.91, and at 720 lines it is at 1.08 to
1.12.

## Method

**Clips.** E is Sintel and F is Big Buck Bunny (Blender Foundation, CC BY 3.0), each from 60 s
in, 480 pictures at 24/s, brought to 1920x1080 by ffmpeg and from there to 1280x720 by
`pieria-scale`. The file of F has only 640x360, so its pictures are smoother than a film's at these
sizes. A to D are the clips of `bench/h264_speed.py`, 210 pictures. `--films DIR` lets that script
make E and F.

**Commands.** The host app's: a rate that is also the cap, a buffer of two seconds, a key picture
every six seconds, default threads. E and F have 3 Mbit/s at 720 lines and 6 at 1080, B to D have 5
and 10, and D in two more rows the films' 3 and 6. libx264's figures hold ffmpeg's reading and
converting of the input, 3.5 to 5 % of them.

**Machine.** x86-64 with 4 cores, SSE4.2 and no AVX, reserved while a job ran, a glibc build.

**Where the compiler puts the code** moves the encoder's time by 3 to 6 %, more than most of what
is compared here. So each version was built four times with functions aligned to 16, 32, 64 and 128
bytes, and the figures are the mean of the four. Single builds had put the same change on either
side of nothing.

## Time

Against libx264, before and now:

| Job | Processor time | Wall time |
|---|---|---|
| E, 720 | 0.92, 0.83 x | 0.88, 0.80 x |
| F, 720 | 1.16, 1.08 x | 1.10, 1.03 x |
| E, 1080 | 0.87, 0.79 x | 0.81, 0.74 x |
| F, 1080 | 0.98, 0.91 x | 0.94, 0.87 x |
| D, 720 | 1.18, 1.06 x | 1.00, 0.90 x |
| D, 1080 | 1.14, 1.03 x | 0.95, 0.85 x |
| D, 720, 3 Mbit/s | 1.22, 1.08 x | 1.00, 0.89 x |
| D, 1080, 6 Mbit/s | 1.17, 1.03 x | 0.98, 0.86 x |
| B, 720 | 1.02, 0.90 x | 0.89, 0.78 x |
| C, 720 | 0.92, 0.83 x | 0.80, 0.72 x |
| B, 1080 | 1.01, 0.88 x | 0.85, 0.74 x |
| C, 1080 | 0.85, 0.79 x | 0.78, 0.72 x |
| E for 60 s, 720 | 0.93, 0.85 x | 0.84, 0.77 x |
| F for 60 s, 720 | 1.20, 1.12 x | 0.99, 0.92 x |

In seconds of processor time F at 720 lines took 15.5 against 14.3, E 17.3 against 20.9. With one
thread on both, F takes 15.1 against 12.4 and E 16.9 against 17.8: libx264 spends more on its
threads than Pieria does, which hides some of the difference.

Peak memory is 43 MiB at 720 lines and 92 at 1080, against 217 and 398. Times on aarch64 weren't
taken in earnest, as the machine was busy.

## Quality

The bytes are those of the version before. BD-rate against libx264, less is better:

| Job | SSIM, luma | VMAF |
|---|---:|---:|
| E, 720 | +22.8 % | −11.2 % |
| F, 720 | +10.5 % | +6.3 % |
| E, 1080 | +23.0 % | −16.5 % |
| F, 1080 | +15.0 % | −6.7 % |
| D, 720 | −29.5 % | −12.6 % |
| D, 1080 | −24.2 % | −12.5 % |

On films the encoder is behind libx264 by SSIM, on all of A to D ahead. The clips hid that too. At
the job's rates, SSIM of luma and VMAF, Pieria and then libx264:

| Job | Mbytes | SSIM, luma | VMAF |
|---|---|---|---|
| E, 720 | 7.65, 7.28 | 0.9918, 0.9927 | 97.3, 96.7 |
| F, 720 | 7.70, 7.62 | 0.9925, 0.9931 | 96.9, 97.2 |
| E, 1080 | 15.29, 14.58 | 0.9934, 0.9941 | 97.6, 96.8 |
| F, 1080 | 15.32, 14.96 | 0.9939, 0.9945 | 96.5, 96.2 |
| D, 720 | 4.81, 4.18 | 0.9822, 0.9730 | 92.5, 91.4 |
| D, 1080 | 8.59, 8.26 | 0.9852, 0.9779 | 91.1, 89.0 |

## Where the time goes

Of the version before, F and E at 720 lines, in % with what each calls:

| | F | E |
|---|---:|---:|
| Coding the macroblocks of a row | 72 | 72 |
| – choosing vectors and lists | 28 | 32 |
| – – half and quarter samples, within it | 16.5 | 19.4 |
| – – whole samples, within it | 7.4 | 9.2 |
| – coding what the prediction leaves | 18.2 | 16.2 |
| – direct and skip without a search | 3.9 | 3.4 |
| Look ahead | 9 | 8 |
| Deblocking | 6.9 | 10.4 |
| CABAC | 5.6 | 4.9 |

**How early macroblocks are settled,** in % of those of P and of B pictures:

| | P: F, E | B: F, E |
|---|---|---|
| Skipped before any search | 9, 2 | 13, 3 |
| Skipped or direct, as is usual around them, without a search | none | 15, 11 |
| Skipped after a full search | 26, 10 | 31, 28 |

So more macroblocks are skipped after a search than before one. Most of these can't be told apart
beforehand without loss, as the table of what was tried shows.

**libx264 with one of its own options off,** its time against its own whole, and the bits it then
takes more by SSIM of luma, for E and F at 720 lines:

| Option | Time | Bits |
|---|---|---|
| `subme=1` | 0.71, 0.82 | +15.8, +11.2 % |
| `partitions=none` | 0.71, 0.80 | +17.2, +2.9 % |
| `bframes=0` | 0.75, 0.85 | +7.9, +1.8 % |
| `no-deblock` | 0.99, 0.98 | +13.0, +20.8 % |
| `rc-lookahead=0` | 0.97, 1.00 | +11.9, +21.7 % |
| `mbtree=0` | 1.02, 1.00 | +12.5, +12.8 % |
| `aq-mode=0` | 0.92, 0.98 | −5.2, +2.6 % |
| `no-8x8dct` | 0.96, 0.97 | +5.6, +6.7 % |
| `no-cabac` | 0.94, 0.94 | +20.7, +16.8 % |
| `me=dia` | 0.94, 0.97 | about 0 |

Its deblocking takes 1 to 2 % of its time and its look ahead at most 3, where Pieria's took 7 to 10
and 8 to 9. Those were the two stages it does in less.

## What was kept

Processor time against libx264, the mean of E and F at 720 lines, one after the other:

| | |
|---|---:|
| Before | 1.034 |
| Deblocking with vector instructions, both chroma planes at once, no inner edges where nothing can differ; a transformed difference already summed isn't summed again; the look ahead's sums in 32 bits | 0.966 |
| Blocks whose error costs less than the cheapest level aren't transformed | 0.941 |

Without the second and third part of the first row the last figure was 3 % higher.

## What was not

Three that change no byte:

- half-sample planes made once for a whole reference picture, 3 % slower: more memory to read;
- a test for blocks without levels ahead of the quantiser, nothing;
- half-sample planes only as wide as asked for, and chroma blocks told empty by their squares, 1 %
  slower each at most.

And these that do, with the time saved on E and F at 720 lines and the mean change of bits over all
twelve jobs, by SSIM of luma and by VMAF:

| | Time | Bits |
|---|---|---|
| Direct without a search up to 100 λ | 5, 1.5 % | +1.3, +0.4 % |
| The same up to 150 λ in every other macroblock | 3.5, 1.4 % | +2.0, +1.4 % |
| Direct by its neighbours up to 200 λ, and more often | 4, 3.6 % | +0.3, +0.2 % |
| Quarter samples along one axis, then the other | 1.5 % | −0.4, +0.8 % |
| The same, fewer of them | 4, 3 % | +0.5, +1.6 % |
| Two half samples left out by their neighbours' sums | 2 % | +0.1, 0.0 % |
| The look ahead by every third macroblock | 1, 1.2 % | +0.2, +1.0 % |
| The look ahead by every fourth | 2.3, 2.5 % | +0.4, +1.1 % |

None is without a loss on some film, so none was kept. The times of this table are from one build
each, so good to a few percent only.

## The clip with cuts

D's extra time is not its cuts, nor its rate control, nor macroblocks coded again:

- **Cuts:** 5 of its 210 pictures are key pictures, and the look ahead went over 213.
- **Coded again:** none of 756,000 macroblocks at 720 lines, 5 of 1,713,600 at 1080.
- **Rate control:** it holds 7 % of the macroblocks coarser. At a constant quantiser, without any,
  the clip takes 1.08 of libx264's time, with the rate 1.05.
- **One scene:** each scene as a clip of its own, at 720 lines, takes 0.77, 0.89, 0.85 and 1.07 of
  libx264's time, and at 1080 0.78, 0.93, 0.84 and 1.28. The last, 75 pictures of a blurred pattern
  that scrolls, is what costs. 77 % of its macroblocks in P pictures end up skipped, all after a
  full search, and 48 % of those in B pictures skipped or direct after one.

These are of one build. In the whole job most of the difference isn't the encoder's: it took 1.1 s
more than libx264 for the 210 pictures at 720 lines before this change, so about 8 for the job's
1,500, of the 31 s that `transcode` took more than ffmpeg on this clip. It now takes 0.3 s more.
