# Subtitles burned in by ffmpeg's `subtitles` filter, observed

Pieria burns subtitles into decoded pictures on the GPU (`docs/decisions/gpu-burn-in.md`). What
ffmpeg's `subtitles` filter does to a 4:2:0 picture was found from its output alone: ffmpeg
8.1.3 with libass 0.17.5, drawing hand-written scripts with the Lato fonts in
`crates/pieria-ass/tests/files/fonts` on `yuv420p` pictures, read back as raw planes. No
filter's or renderer's code was read.

## Which matrix subtitle colours take

A 64x64 black picture had two shapes drawn on it: opaque red (R'G'B' 255, 0, 0) on the left and
blue at half opacity on the right, with the picture tagged by `setparams` or not, and the
script's `YCbCr Matrix` header set or left out. The Y', Cb and Cr code values read back:

| `YCbCr Matrix` | Picture tagged | Red | Blue at half opacity |
|---|---|---|---|
| left out | none, BT.709, BT.601, BT.2020, or BT.709 full range | 81, 90, 240 | 28, 184, 119 |
| `TV.601` | none or BT.709 | 81, 90, 240 | 28, 184, 119 |
| `TV.709` | none or BT.709 | 63, 102, 240 | 24, 184, 123 |
| `None` | none | 81, 90, 240 | 28, 184, 119 |
| `None` | BT.709 | 63, 102, 240 | 24, 184, 123 |
| `PC.709` | none or BT.709 | 54, 98, 255 | 17, 192, 122 |
| `PC.601` | none or BT.709 full range | 76, 84, 255 | 22, 192, 118 |
| `TV.709` | BT.709 full range | 63, 102, 240 | 24, 184, 123 |
| `None` | BT.709 full range | 54, 98, 255 | 17, 192, 122 |
| `TV.FCC` | none or BT.709 full range | 82, 90, 240 | 28, 184, 119 |
| `PC.240M` | none or BT.709 full range | 54, 98, 255 | 19, 192, 121 |
| `Bogus` | none or BT.709 full range | 81, 90, 240 | 28, 184, 119 |

So the filter codes colours with the matrix and range the script names, and puts the codes
out as they come, whatever the picture's own matrix and range: `PC.709` and `PC.601` give
full-range codes in a narrow-range picture, `TV.709` narrow-range codes in a full-range one.
With the header left out, or a value it doesn't know, it uses BT.601's narrow range. Only with
`None` does it use the picture's own matrix and range (BT.601 narrow where the picture says
nothing). White and grey text comes out the same with every matrix (Cb and Cr at 128), not with
every range.

At 10 bits (`yuv420p10le`) the codes are the 10-bit quantisation, not the 8-bit codes times
four: `TV.709` red is 250, 411, 961 (exactly 250.2, 409.3, 960), `PC.709` red 216, 394, 1021
(217.5, 394.8, 1023), the header left out 325, 362, 961; ffmpeg's chroma is up to 2 code values
off the exact ones.

Pieria codes colours the same way (`docs/decisions/gpu-burn-in.md`). `tests/files/colours.ass`,
solid orange text, drawn with each of the six settings by ffmpeg on a flat picture tagged BT.709
narrow range and by Pieria with the coding the setting names, gives the text's fill (the
commonest Y', and Cb and Cr, among the samples changed):

| `YCbCr Matrix` | ffmpeg | Pieria |
|---|---|---|
| left out | 146, 53, 193 | 146, 53, 193 |
| `TV.601` | 146, 53, 193 | 146, 53, 193 |
| `PC.601` | 151, 42, 201 | 151, 43, 202 |
| `TV.709` | 141, 59, 189 | 141, 59, 189 |
| `PC.709` | 146, 49, 197 | 146, 49, 197 |
| `None` | 141, 59, 189 | 141, 59, 189 |

Pieria computes the exact codes; `PC.601`'s chroma is one code value off ffmpeg's, as ffmpeg's
red chroma is under `PC.709` and `PC.601` (98 and 84 where the exact codes round to 99 and 85).

## Against Pieria's composite

`crates/pieria-gpu/tests/files/burn.ass` (white dialogue with an outline and a half-transparent
shadow, an orange sign at a quarter transparent with a blue outline, a fade, two lines in light
green), with `YCbCr Matrix: None` on a picture tagged BT.709 narrow range, so both convert with
BT.709, was drawn by ffmpeg on a 640x360 picture whose samples are a formula (the tests make the
same picture) and by Pieria (`pieria-ass`'s bitmaps and the CPU's maths of the composite). The
box of the samples either changed, plus 8 around it, scored with SSIM (`pieria-quality`'s
Gaussian window), the sign and the dialogue apart:

| Picture | Area | Y | Cb | Cr | All |
|---|---|---|---|---|---|
| 0.5 s | dialogue | 0.9669 | 0.9985 | 0.9922 | 0.9764 |
| 1.5 s | sign | 0.9608 | 0.9555 | 0.9842 | 0.9638 |
| 1.5 s | dialogue, fading in | 0.9641 | 0.9981 | 0.9858 | 0.9734 |
| 2.5 s | sign | 0.9608 | 0.9555 | 0.9842 | 0.9638 |
| 2.5 s | two lines | 0.9653 | 0.9883 | 0.9907 | 0.9733 |

The rest of each picture is the picture drawn on, sample for sample, in both. What differs is
the drawing itself (`pieria-ass` against libass, `docs/observations/ass-rendering.md` scores
0.90 to 0.99 on black), not the composite: the scores are in that range.

## Picture subtitles laid over by ffmpeg's `overlay`

Melete burns picture subtitles in with `scale` and `overlay` rather than `subtitles`. ffmpeg
9.0.2 laid `pieria-subs`'s PGS test stream (`crates/pieria-subs/tests/files/pgs.mkv`, a 1920 ×
1080 frame) over a flat grey 1920 × 1080 `yuv420p` picture with Melete's filter graph
(`scale=1920:1080:force_original_aspect_ratio=decrease`, then
`overlay=x=(W-w)/2:y=H-h:eof_action=pass:repeatlast=0`), with the picture tagged by `setparams`
or not. The commonest Y', Cb and Cr code values in the object drawn in palette entry 7 (Y' 120,
Cr 100, Cb 200 in the stream; R'G'B' 71, 121, 255 once decoded by BT.709's matrix, blue
clipped):

| Picture tagged | Entry 7 |
|---|---|
| BT.709 | 119, 192, 101 |
| BT.601 (`smpte170m`) | 120, 194, 97 |
| none | 120, 194, 97 |

BT.709's matrix gives 119.1, 191.9 and 100.6 for that R'G'B', BT.601's 120.2, 194.3 and 96.5.
So `overlay` codes the subtitle's R'G'B' with the picture's own matrix (BT.601 where the picture
says nothing), in its narrow range: what `YCbCr Matrix: None` does for the `subtitles` filter.
Pieria codes picture subtitles the same way (`docs/decisions/burn-in-from-matroska.md`); for a
picture that says nothing, it takes BT.709 above 576 lines as the rest of its burn-in does.

The same graph laid `pieria-subs`'s VobSub test stream (`vobsub.mkv`, a 720 × 576 frame) over a
1280 × 720 picture: the frame scaled to 900 × 720, 190 pixels in from the left. The box of
luma samples it changed (by more than 2 code values) in each of its four pictures with an end,
against the box of pixels more than 8 of 255 opaque in Pieria's `Picture::fitted` on the same
pictures:

| Rectangle in the frame | ffmpeg | Pieria |
|---|---|---|
| 100 × 20 at 40, 400 | 239-366, 501-524 | 239-366, 501-524 |
| 300 × 30 at 200, 380 | 439-816, 476-512 | 439-816, 476-512 |
| 64 × 16 at 10, 10 | 202-283, 12-32 | 202-283, 12-33 |
| 130 × 12 at 500, 450 | 814-978, 563-577 | 814-978, 563-577 |

The places agree to the pixel but for one edge, one pixel lower in Pieria, likely where the
filters differ. The fifth picture, which never stops, ffmpeg didn't show at all, as
`docs/decisions/vobsub-subtitles.md` records.

## Times after a seek

Melete starts a transcode part-way into a file with `-ss O` before `-i` and no `-copyts`, and
burns text subtitles in through `setpts=PTS+O/TB,subtitles=…,setpts=PTS-O/TB`; picture
subtitles go through `overlay` with no `setpts`. ffmpeg 9.0.2's output, on a 6 s `testsrc2`
H.264 stream at 25 frames a second with a keyframe every 2 s, in Matroska:

- `-ss 2.000` before `-i`, through `showinfo`: the first picture has PTS 0, the next 0.04. With
  `-copyts` as well, 2 and 2.04.
- `-ss 1.000`, a second past the keyframe: the first picture still has PTS 0, so the pictures
  before the seek point are decoded and dropped and the one at 1 s counts from 0.
- The same file with an ASS track (events at 1 s and 3 s) or `pieria-subs`'s VobSub test track
  (pictures at 1, 3, 6, 8 and 10 s), copied out after `-ss 1.000`: the events at 0 and 2 s, the
  pictures at 0, 2, 5, 7 and 9 s. The seek moves every stream of the input by the same amount.

So after `-ss O` the filters see each picture at its time in the file less O (less the file's
start, which was 0 here). Adding O back puts the pictures on the times of the ASS file Melete
converts for burning in, which ffmpeg writes without a seek, from the file's start; taking it
off again restores the encoder's times. `overlay` needs neither, as the subtitle stream it
reads was moved by the same seek. In both, the subtitle at time T in the file is drawn on the
picture at T. The `subtitles` filter itself wasn't run here (this build lacks libass); that
it draws at each picture's PTS is what `setpts` before it relies on.

## On PQ and HLG pictures

Melete burns subtitles into HDR pictures it doesn't tone-map with the same two filters. ffmpeg
9.1 with libass drew four 32 × 32 boxes from a script (opaque white, opaque grey 128, opaque
red, white at alpha `&H80&`) on a black 128 × 32 `yuv420p10le` picture tagged by `setparams`
as SDR BT.709, PQ or HLG (BT.2020 primaries and matrix, narrow range), with the script's
`YCbCr Matrix` set to `None`, `TV.709` or left out. Y', Cb and Cr at each box's centre:

| Picture tagged | `YCbCr Matrix` | White | Grey | Red | White at half alpha |
|---|---|---|---|---|---|
| BT.709 | `None` or `TV.709` | 939, 514, 514 | 503, 514, 514 | 250, 411, 961 | 498, 514, 514 |
| BT.709 | left out | 939, 514, 514 | 503, 514, 514 | 325, 362, 961 | 498, 514, 514 |
| PQ or HLG | `None` | 939, 514, 514 | 503, 514, 514 | 294, 388, 961 | 498, 514, 514 |
| PQ or HLG | `TV.709` | 939, 514, 514 | 503, 514, 514 | 250, 411, 961 | 498, 514, 514 |
| PQ or HLG | left out | 939, 514, 514 | 503, 514, 514 | 325, 362, 961 | 498, 514, 514 |
| PQ, full range | `None` | 1019, 512, 512 | 512, 512, 512 | 268, 369, 1021 | 537, 513, 513 |

`overlay`, in Melete's graph for picture subtitles, laid `pieria-subs`'s PGS stream over black
1920 × 1080 `yuv420p10le` pictures tagged the same ways. The commonest codes where it drew, in
a picture showing the stream's palette update (entry 2 grey at alpha 180, entry 7 a blue):

| Picture tagged | Grey | Blue |
|---|---|---|
| BT.709 | 188, 512, 512 | 168, 452, 768 |
| PQ or HLG | 188, 512, 512 | 196, 440, 768 |

So both put SDR code values into PQ and HLG pictures as they are: the transfer and primaries
are left alone, and only the matrix changes, BT.2020's where the filter takes the picture's
own (`None`, and `overlay`). Read as PQ, the white code 939 is 9,890 cd/m2, which displays
clip to their peak; read as HLG on BT.2100's 1,000 cd/m2 reference display, 993 cd/m2. The
grey, 0.50 of SDR's signal, comes out at 93 cd/m2 on PQ and 51 on HLG. Pieria places SDR's
white at BT.2408's 203 cd/m2 instead (`docs/decisions/gpu-burn-in.md`):
10-bit narrow-range codes 573 (PQ) and 721 (HLG) for white, 428 and 454 for the same grey
(38 cd/m2, as on an SDR display whose white is 203).

Pieria lays subtitles over the picture's PQ or HLG signal, as SDR's are laid over its gamma
signal. Worked out from PQ's equations rather than measured: black at alpha 128 of 255 over a
1,000 cd/m2 background comes out at 24 cd/m2 when blended in PQ's signal, against 498 in
linear light: 2.4 % of the background, where the same blend in SDR's signal leaves 19 %. So
dark outlines and shadows look heavier on bright HDR backgrounds than on SDR ones.
