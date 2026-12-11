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

So the filter converts with the matrix the script names, whatever the picture is; with the
header left out it uses BT.601's narrow range, whatever the picture is; only with `None` does it
use the picture's own matrix (BT.601 where the picture says nothing). `PC.709` gives BT.709's
full-range codes, written into the narrow-range picture as they are. White and grey text comes
out the same with every matrix (Cb and Cr at 128).

Pieria converts with the output's matrix, range and depth for now; scripts that name
`TV.709`, or leave the header out on BT.709 pictures, come out in other colours than ffmpeg
draws them (red's luma 63 against 81), and white text doesn't change.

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
