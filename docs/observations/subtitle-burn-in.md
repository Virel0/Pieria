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
