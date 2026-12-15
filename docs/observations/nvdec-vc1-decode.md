# Decoding VC-1 through NVDEC, as observed

`pieria gpu-decode --api nvdec` was run on 2026-12-15 on the NVIDIA GPU of
`nvdec-av1-decode.md`, the binary built for x86-64 against glibc. Each stream's pictures were
written as YUV4MPEG2 and compared, picture by picture in output order, by MD5 with what ffmpeg's
software decoder puts out, used as a black box. The streams were three of the four of `vaapi-vc1-decode.md`; the progressive
Advanced profile one, whose own ffmpeg decode reports errors, wasn't run.

| Stream | Pictures | Matching |
|---|---|---|
| Advanced, interlaced (1920x1080, I, P and B frame pictures) | 725 | all 725 |
| Simple (352x288, I and P) | 595 | 11: exactly its I pictures |
| Main (352x288, I and P) | 595 | 10, as many as it has I pictures |

Every run ended with status 0: no driver error, no picture dropped or skipped. The interlaced
stream took 2.2 s from start to end.

## What this says about Pieria's front end

NVDEC reads the picture layer itself, bitplanes included, and takes from Pieria the picture's
data, where its slices start, its anchors' surfaces and the sequence's and entry point's flags.
The interlaced stream decoding exactly means the front end's picture order, anchors, surfaces
and flags are right for interlaced frame pictures with B pictures. So where VA-API's decode of the
same stream differs (`vaapi-vc1-decode.md`), the most likely place is what Pieria writes for the
driver to read in place of the picture layer, the bitplane buffer above all, not the stream logic.

## The Simple and Main P pictures

Each P picture differs from the first one on, and the error grows from each P picture to the
next: the Simple stream's luma PSNR is 38.54, 31.38, 27.60 and 23.06 dB over its pictures 1 to 4.
In the Simple stream's picture 1 (a P picture, `PQINDEX` 5, `MVMODE` 1-MV, so quarter-sample
bicubic motion compensation):

- 345 of the 396 macroblocks differ, and half the luma samples. Most luma differences are 1 to 3,
  more often with Pieria's sample higher; some macroblocks with strong edges differ by up to 90.
- Macroblocks that ffmpeg reports skipped (`-debug mb_type`) in the still part of the picture
  are identical; some skipped macroblocks elsewhere differ by 1 to 3 over most of their samples.
  A skipped macroblock has no residual, so its motion vector or its prediction differs there.
- Many 4x4 areas of the colour difference planes differ by exactly +6, -6 or ±4 throughout, as a
  different DC coefficient of a 4x4 or 8x4 transform would give.
- Differences aren't gathered at block edges, so they don't come from a filter at the edges.

The rounding control value of clause 8.3.7, which these profiles derive from the picture
sequence and NVDEC has no field for, can change a motion-compensated sample by at most 1
(clause 8.3.6.2), so it alone doesn't explain picture 1. The flags Pieria gives for these
profiles were checked against the streams' `STRUCT_C` (annex J, table 263) and against
`CUVIDVC1PICPARAMS` field by field, and match. A wrong `MAXBFRAMES`, `VSTRANSFORM`, `DQUANT`,
`EXTENDED_MV`, `MULTIRES` or `RANGERED` would change how many bits NVDEC reads and break the I
pictures or the whole picture, which isn't what happened.

## ffmpeg's own NVDEC decode of the same streams

To tell a limit of NVDEC from a fault in what Pieria gives it, the Simple and Main streams were
decoded on the same GPU by ffmpeg 6.1.1's NVDEC path, as a black box (`-hwaccel cuda
-hwaccel_output_format cuda`, the pictures brought back with `hwdownload`, so a fallback to
software decoding would have failed instead of passing unnoticed), with per-picture MD5s
(`-f framemd5`) in output order:

| Stream | Pictures | Same as ffmpeg's software decoder | Same as Pieria through NVDEC |
|---|---|---|---|
| Simple | 595 | 11, its I pictures | all 595 |
| Main | 595 | 10, its I pictures | all 595 |

ffmpeg's NVDEC decode differs from its software decoder on the same pictures, and agrees with
Pieria's NVDEC decode picture for picture. So the P picture differences come from NVDEC's
decoding of these profiles, not from Pieria's front end or the parameters it passes.

So NVDEC isn't chosen for VC-1 (`gpu-vc1-decode.md`): it decodes the Advanced profile stream at
hand exactly, and the Simple and Main ones as ffmpeg's own NVDEC path does but not as the
software decoder does; its speed hasn't been compared with ffmpeg's.
