# MPEG-2 video's sequence header, as observed

MPEG-2 video describes itself in a sequence header and the extensions after it. ITU-T H.262,
which defines them, is available only behind an ITU account, so `pieria_headers::mpeg2` reads
them as observed here.

No specification text was consulted. The model that wrote this code may have met descriptions
of these fields in its training; every field read is one confirmed below.

## Files observed

31 encodes from ffmpeg's `mpeg2video` encoder, each asked for known values: 7 sizes from 64x48
to 1920x1080; 10 frame rates from 12 to 60; square pixels and 4:3, 16:9 and 2.21:1 pictures;
4:2:2 chroma; interlacing, top and bottom field first; colour primaries, transfer and matrix set
to distinct codes; the Simple, Main, High and 4:2:2 profiles. ffmpeg is the only MPEG-2 encoder
at hand, which the project accepted for this format (`docs/decisions/codec-headers-free-specs.md`),
as each field's value is checked against what the encode was asked for as well as against ffprobe.
Some were also muxed into Matroska, MP4 and transport streams.

## Sequence header (start code `00 00 01 B3`)

| Bits | Observed | Confirmed by |
|---|---|---|
| 12, 12 | width and height | the size asked for, in all 7 |
| 4 | an aspect code | 1 for square pixels, 2 for a 4:3 picture, 3 for 16:9, 4 for 2.21:1: as asked, and ffprobe's sample aspect ratio is the picture's shape over the size's (64:45 for 16:9 at 720x576). ffmpeg chose 2 and 3 itself for sizes whose square pixels make 4:3 or 16:9 |
| 4 | a frame rate code | 1 to 8: 24000/1001, 24, 25, 30000/1001, 30, 50, 60000/1001, 60, as asked |
| the rest | bit rate, buffer size and quantiser matrices | not read |

## Sequence extension (`00 00 01 B5`, then 4 bits `0001`)

| Bits | Observed | Confirmed by |
|---|---|---|
| 8 | profile and level | ffprobe's: `0x48` Main and level 8, `0x44` Main at 4, `0x46` Main at 6, `0x58` Simple at 8, `0x14` High at 4; with the top bit set, `0x85`, the 4:2:2 profile at level 5. The profile is bits 4 to 6, the level the low 4 |
| 1 | progressive sequence | 1 in every progressive encode, 0 in both interlaced ones |
| 2 | chroma format | 1 for 4:2:0, 2 for 4:2:2, as asked |
| 2, 2 | size extensions | always 0; other values are refused, as no size above 4095 was made |
| 12, 1, 8 | bit rate and buffer extensions, a marker | not read |
| 1 | low delay | 0 in every encode, where ffprobe reported one frame held back for B-pictures (`has_b_frames` 1); read as a reorder count of 1, and 1 isn't interpreted |
| 2, 5 | frame rate n and d | the rate is the code's × (n + 1) / (d + 1): 12 fps was 24 × 1/2, 15 was 25 × 3/5; 0 and 0 otherwise |

## Sequence display extension (`0010`)

3 bits of video format, then a colour flag; when set, three bytes: the primaries, the transfer
and the matrix, as ITU-T H.273 code points. Encodes asked for (1, 6, 5) and (5, 1, 6) wrote those
codes in that order, and ffprobe named them so. The display size after them isn't read.

## Picture coding extension (`1000`)

After the first picture's header (`00 00 01 00`): 28 bits not read, then the progressive frame
flag, 1 in every progressive encode and 0 in both interlaced ones, where ffprobe gave field
orders `tt` and `bb`. Video is reported interlaced when neither the sequence nor its first
picture is progressive, progressive when the sequence is, and unknown when the sequence isn't
but the first picture is, or isn't at hand: Matroska and MP4 carry the sequence header and its
extensions as setup data, so the first frame is read for the picture.

## Picture header (`00 00 01 00`)

10 bits of temporal reference, then 3 bits of coding type: 1 in every picture ffprobe called an
I-picture and flagged as a keyframe, 2 in every P-picture, across the encodes' 39 pictures
compared. A transport stream's keyframes are its I-pictures, where its packets don't mark them.

## Not read

MPEG-1 video has the same sequence header without the extensions, but its aspect code is a pixel
shape, not a picture's: ffmpeg wrote codes 2, 8 and 14 for what it was asked, so it isn't read.
