# Decoding VC-1 through VA-API, as observed

`pieria gpu-decode --api vaapi` was run on 2026-12-14 on the low-power x86-64 machine of
`vaapi-decode.md`: Intel's iHD driver 26.3.5, libva 2.24.0, VA-API 1.24, whose `vainfo` lists
decoding (`VAEntrypointVLD`) for `VAProfileVC1Simple`, `VAProfileVC1Main` and
`VAProfileVC1Advanced`. Every picture was compared with ffmpeg 9.1's software decoder, used as a
black box (`-fps_mode passthrough`, `-f framemd5`), picture by picture in output order. The streams
were four VC-1 streams available for testing but not for the repository:

| Stream | What it has | Pictures matching |
|---|---|---|
| Advanced, interlaced | 1920x1080, frame-interlaced I, P and B pictures, every bitplane mode but Diff-2 and raw, `DQUANT` 1, 725 pictures | first 46, then the driver failed |
| Simple | 352x288, I and P pictures, `VSTRANSFORM`, Diff-6 and Norm-6 `SKIPMB`, 595 pictures | first 1, then the driver failed |
| Main | 352x288, as Simple with `DQUANT` 1, loop filter and intensity compensation, 595 pictures | first 1, then the driver failed |
| Advanced, progressive | 352x288, I pictures only, range mapping, coded sizes changing at entry points, start code emulation in its data | none: the driver failed at the first |

"The driver failed" is `vaSyncSurface` answering `VA_STATUS_ERROR_DECODING_ERROR`, which stops the
decoder (status 5).

ffmpeg's own VA-API decoding (`-hwaccel vaapi`), as a black box on the same machine, decoded the
interlaced stream identically to its software decoder, all 725 pictures, and failed the Simple and
Main streams at their first P picture with the same error. So the driver decodes interlaced
Advanced profile pictures exactly when given what it expects, and fails these Simple and Main P
pictures whoever hands them on. libva's own trace (`LIBVA_TRACE`) of ffmpeg's picture parameter
buffers on the interlaced stream's first 46 pictures held the values Pieria's held, but for
`max_b_frames` (7 there; it is a Simple and Main field) and fields carried over from the picture
before into pictures that don't code them. The trace doesn't show bitplane buffers.

## What the driver takes

- **Slice data and `macroblock_offset`.** The BDU after its start code, as stored, emulation
  prevention bytes kept, with `macroblock_offset` counted in the bits with those bytes taken out.
  Counting them in failed the first picture whose header held one.
- **The bitplane buffer's layout.** Moving `SKIPMB` to bit 0, 2 or 3 of the nibble gave the same
  pictures as leaving it out; only bit 1 changed them. Swapping nibbles in a byte, or padding each
  row to 12, 16, 32 or 64 bytes, made the pictures worse; two of those buffers hung the video
  engine (the kernel reset it, and later runs went on).
- **I and BI pictures' bits complemented.** The interlaced stream's first picture with content
  codes `FIELDTX` and `ACPRED` in row-skip and column-skip modes with `INVERT` 1, the decoded
  planes all 1 but at three macroblocks. It decoded identically with both planes' bits
  complemented in the buffer, or with `ACPRED` complemented and `FIELDTX` left out (all 0, one
  macroblock from complemented here); as decoded, with `ACPRED` as decoded, or with the planes at
  other bits of the nibble, it didn't. `SKIPMB` and `DIRECTMB` of the B pictures around it, coded
  in the same modes, decoded identically as decoded and worse complemented.
- **Where it still differs.** The next I picture codes both planes in Norm-6 mode (3x2 tiles,
  `INVERT` 1). With complemented bits, 35 of its 8,160 macroblocks differed (48.96 dB PSNR),
  every one in a tile holding an exception; with every plane's bits 0, 53.08 dB; no bit position, polarity,
  order of a tile's bits, or order of tiles tried made it identical. The Simple stream's first P
  picture codes `SKIPMB` in Diff-6 mode (2x3 tiles), and Pieria's plane matched ffmpeg's skipped
  macroblocks (`-debug mb_type`) at every macroblock, so 2x3 tiles and Diff-1 read as ffmpeg reads
  them; 3x2 tiles weren't checked so.
- **Not the Norm-6 reader, as far as could be seen.** Clause 8.7.3.4 (figures 89 and 90, table 81)
  was read again against the reader line by line, and no difference was found: the tiling choice,
  the start of the tiles, the column-skip and row-skip remainders (none in this picture: 68 rows
  and 120 columns tile exactly), the code table and the bit order in a tile. On the hardware,
  with every buffer one a stream could carry (no malformed layouts):
  - with the picture's Norm-6 tiles read as all 0, 18 macroblocks differed, and 15 of them are
    where the reader places an exception, the 3 others beside one: the tiles' places and the
    exceptions' places in them are what the picture needs;
  - moving each tile's exceptions to every other place in it (six runs) made no run identical,
    and some tiles holding a single exception differed whatever its place;
  - a search flipping one plane bit of one macroblock at a time brought the differing
    macroblocks from 35 to 14, mostly by clearing `ACPRED` from macroblocks that hold one in
    pairs side by side, which no rule of the specification explains.

The progressive stream's own ffmpeg decode reported errors on 14 of its 214 pictures and dropped
them, so it is no reference; range mapping, which it uses, wasn't checked against a decoder.

`pieria-vaapi`'s buffers for VC-1 follow these observations (`gpu-vc1-decode.md`); since the
pictures still differ, `auto` doesn't choose VA-API for VC-1.

## What decodes where

| Profile | VA-API (Intel's iHD 26.3.5) | NVDEC (`nvdec-vc1-decode.md`) |
|---|---|---|
| Simple | first picture; the driver fails P pictures | every I picture; every P picture differs |
| Main | first picture; the driver fails P pictures | every I picture; every P picture differs |
| Advanced, interlaced frames | first 46 of 725 pictures, then a driver error | all 725 pictures |
| Advanced, progressive | not checked (the one stream at hand is damaged) | not run |

Only the interlaced Advanced profile stream decodes exactly, and only through NVDEC; nothing
decodes every profile, and no interface's speed has been compared with ffmpeg's, so `auto`
refuses VC-1 everywhere.
