# VP9's configuration and light in MP4, as observed

How ffmpeg 9.0.2 writes VP9's format, colour and HDR light into an MP4 sample description
(`vp09`), and how ffprobe 9.0.2 reads them back. Both were run as black boxes on 2026-12-23; no
source or specification of these boxes was read. The files were `testsrc2` at 64x64 encoded with
libvpx-vp9 for each pixel format and colour below, and copies of one of them (10-bit PQ with a
mastering display) with single boxes changed, renamed to `free`, cut short or added.

## `vpcC`

12 bytes in every file but one:

| Pixel format and colour | `vpcC` |
|---|---|
| yuv420p, BT.709, narrow | `01000000 00 0a 82 010101 0000` |
| the same, full range | `01000000 00 0a 83 010101 0000` |
| yuv420p, nothing specified | `01000000 00 0a 82 020202 0000` |
| the same, chroma sited left | `01000000 00 0a 80 020202 0000` |
| yuv420p10le, BT.2020 PQ | `01000000 02 0a a2 091009 0000` |
| yuv420p10le, BT.2020 HLG | `01000000 02 0a a2 091209 0000` |
| yuv420p12le, BT.2020 PQ | `01000000 02 0a c2 091009 0000` |
| yuv422p10le, BT.709 | `01000000 03 0a a4 010101 0000` |
| yuv444p, BT.709 | `01000000 01 0a 86 010101 0000` |
| gbrp, full range, sRGB transfer | `01000000 01 0a 87 010d00 0000` |

So: a version of 1 and flags, the profile, the level, a byte with the bit depth in its top four
bits, the chroma format in the next three (0 and 1 for 4:2:0, 2 for 4:2:2, 3 for 4:4:4) and the
full range flag in the last, H.273's primaries, transfer and matrix, and two bytes of 0. For
yuv440p ffmpeg says the format is unsupported and writes an empty box, which ffprobe then
refuses to open.

**The level isn't to be relied on.** It was 10 at 64x64 and 40 (`28`) at 1920x1080, at 24 frames
a second and at 60 alike, though a level bounds the samples a second as well as the picture.
ffprobe reports no level (-99) for any of the files, `vpcC` or not.

## `mdcv`, `clli`, `SmDm` and `CoLL`

ffmpeg writes a mastering display and content light level as `mdcv` and `clli`, laid out as for
HEVC (`mp4-to-matroska.md`): `33c286c4 1d4c0bb8 84d03e80 3d134042 00989680 00000032` and
`0190 0064` for a P3 display of 0.005 to 1,000 cd/m2, MaxCLL 400 and MaxFALL 100. It wrote no
`SmDm` or `CoLL`, but ffprobe reads both, as boxes put in their place showed:

- `SmDm`: a version of 0 and flags, then eight 16-bit values ffprobe gives over 65,536 as red's,
  green's, blue's and white's x and y, a 32-bit peak it gives over 256 and a 32-bit black over
  16,384. Those are the units and order of AV1's mastering display metadata.
- `CoLL`: a version of 0 and flags, then MaxCLL and MaxFALL as 16 bits each.
- Either with a version of 1 is passed over.
- With both kinds present, the one that comes first in the sample description is taken.

A cut `mdcv` makes ffprobe refuse the file, and it reads a cut `SmDm` on into the bytes after it.
Pieria leaves a cut box out and reads the rest.

## Which colour ffprobe takes

| Sample description | ffprobe's primaries, transfer, matrix and range |
|---|---|
| `colr` and `vpcC` agree, or only `colr` | `colr`'s |
| `colr` and `vpcC` differ | `colr`'s |
| only `vpcC` | `vpcC`'s |
| only `vpcC`, of version 0 | the frame's matrix and range, the rest unknown |
| neither | the frame's matrix and range, the rest unknown |

Pieria does the same, except that VP9's frames come before either box for what they say, the
matrix and range (`docs/decisions/probe-report.md`). The two differ only where a file's boxes
contradict its frames.

## The probe against ffprobe

Compared: the profile, bit depth, chroma format, primaries, transfer, matrix, range and level,
8 fields a file.

- 19 files as ffmpeg wrote them (the formats above but 4:4:0, other sizes and frame rates,
  copies from WebM and IVF, and a fragmented file): all 152 values match. Before, the profile
  and chroma format were missing from all of them, as from WebM files.
- The 11 VP9 files in `crates/pieria-cli/tests/files`, WebM and MP4: all 88 match.
- 24 altered copies ffprobe opens: 181 of 192 match. Of the other 11, 3 are where the boxes
  contradict the frame, as above, and 8 are in three copies whose first frame was spoilt, where
  ffprobe gives no pixel format and Pieria gives what `vpcC` says; in one of those `vpcC` was
  also made wrong.
- 5 copies ffprobe refuses (a cut or empty `vpcC`, a cut `mdcv`), and the 4:4:0 file, are read
  from their frames.

## What wasn't covered

No MP4 file from another muxer was at hand, so `SmDm` and `CoLL` are known only from how ffprobe
reads them. Tone mapping with an MP4 file's light wasn't run on a GPU: a unit test checks that
the decoder is told the same for `vp9-pq-mastering-256x144.mp4` as for the WebM file it was
copied from, whose tone mapping `vp9-probe-colour.md` records.
