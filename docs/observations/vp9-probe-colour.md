# VP9's colour in the probe, and its mastering metadata, as observed

On 2026-12-18 the probe was given VP9's bit depth and colour from the first key frame's header,
with the container's colour beside it, and tone mapping VP9 was given the mastering display and
`MaxCLL` from the Matroska `Colour` element. The inputs were the repository's VP9 test files,
`crates/pieria-cli/tests/files/vp9-*`, among them `vp9-pq-mastering-256x144.webm`, made for this:
4 frames of 10-bit BT.2020 PQ whose `Colour` element gives a mastering display of 0.005 to
1,000 cd/m2, `MaxCLL` 400 and `MaxFALL` 100, with `testsrc2`'s codes scaled so its brightest
parts, read as PQ, are near 390 cd/m2.

## The probe against ffprobe

ffprobe 9.0.2 was run as a black box on each file: `pix_fmt`, `color_primaries`,
`color_transfer`, `color_space` and `color_range`. Every value matched on all 8 files. The x86-64
build gave the same as the development build on 6 of them and on the mastering file's first
version (the same colour and depth, brighter pictures); the MP4 copy without `colr` was made
later.

| File | ffprobe | Pieria: depth, primaries, transfer, matrix, full range |
|---|---|---|
| `vp9-altref-256x144.webm` | yuv420p, unknown, unknown, unknown, tv | 8, 2, 2, 2, false |
| `vp9-altref-256x144.mp4` (no `colr`) | the same | the same, from the frame alone |
| `vp9-bt709-full-256x144.webm` | yuv420p, bt709, bt709, bt709, pc | 8, 1, 1, 1, true |
| `vp9-bt709-full-256x144.mp4` (no `colr`) | yuv420p, unknown, unknown, bt709, pc | 8, 2, 2, 1, true |
| `vp9-pq-256x144.webm` | yuv420p10le, bt2020, smpte2084, bt2020nc, tv | 10, 9, 16, 9, false |
| `vp9-pq-mastering-256x144.webm` | the same | the same |
| `vp9-four-four-four.webm` | yuv444p, unknown, unknown, unknown, tv | 8, 2, 2, 2, false |
| `vp9-twelve-bit.webm` | yuv420p12le, unknown, unknown, unknown, tv | 12, 2, 2, 2, false |

Before, the probe gave no bit depth for any of them, and no colour for the MP4 copies.

## `transcode` unchanged

`transcode` keeps its own reading of VP9's depth and the container's own colour for its tags.
To check that, the merged main branch and this change were each built for x86-64 and run through
Intel's VA-API driver (iHD), on the 7 files there were then: whole MP4 files in H.264 and H.265 at QP 12,
with `--api vaapi` and `--api auto`, and HLS from 0 and 0.5 s. All 35 runs of each build exited
with the same status and message (0, or 2, 4 or 5 where refused), and the 19 outputs written were
byte-identical between the two builds. The mastering file was remade with dimmer pictures after
that run; its 4 whole-file runs were repeated on it with the same outcome: the same statuses, and
both outputs byte-identical.

The stills (`trickplay`, `black-frames`) keep the container's own colour too; a unit test checks
it on the MP4 copy without `colr`, and it wasn't run on a GPU.

## Tone mapping with the mastering metadata

Both builds decoded the mastering file through NVIDIA's Vulkan Video driver with
`gpu-decode --depth 8 --tonemap sdr`, and transcoded it to H.264 MP4 at QP 12 with the same
tone mapping through its Vulkan Video encoder. ffmpeg 9.0.2's `libplacebo` filter
(`tonemapping=bt.2390`, to BT.709 at narrow range) made the black-box pictures from the same
file, and from its frames copied into IVF, which carries no metadata, with the same colour set
on them. Mean luma is over the 4 pictures' 8-bit codes; PSNR is ffmpeg's `psnr` filter on luma.

| Pictures | Mean luma | Brightest luma code |
|---|---|---|
| Pieria with the metadata | 166.3 | 235 |
| Pieria without (main branch) | 160.9 | 235 |
| `libplacebo` with the metadata | 92.1 | 186 |
| `libplacebo` without | 94.8 | 189 |

With the metadata, Pieria tone-maps from a white of 400 cd/m2 (`MaxCLL`) instead of the 1,000
it assumes: BT.2390's knee starts higher, so less of the picture is compressed and it comes out
brighter; with and without differ by 29.9 dB. `libplacebo` goes the other way, darker by 2.7
codes, and stays far from Pieria's pictures: 9.5 dB with the metadata (10.2 dB from Pieria's
without). `gpu-shaders.md` records that `libplacebo` does more than BT.2390 describes and that
Pieria's pictures come out brighter, at 21 dB there; these pictures are further apart. The
transcode's pictures match `gpu-decode`'s at 52.5 dB, after the encoder, so `transcode` takes the
same light, and both transcodes were tagged BT.709.

## What wasn't covered

MP4's `mdcv` and `clli` boxes weren't read for VP9 then, and no file here had them; they are
since `vp9-in-mp4.md`. A file whose first
frame isn't a key frame that reads gets no depth or colour from the probe, and none was tried.
