Decision: `pieria trickplay FILE DIR --width W` makes Melete's seek-bar previews as its ffmpeg
command line does (`docs/observations/stills.md`). It reads the first video stream (or
`--stream N`) of a Matroska, MP4, AVI, ASF or transport stream file, H.264, H.265 or AV1 decoded on a GPU
and MPEG-2 and MPEG-4 Part 2 on the processor, as the other three are with `--api cpu` or without a GPU interface
(`h264-cpu-path.md`, `hevc-cpu-path.md`, `av1-cpu-path.md`),
and decodes only the keyframes the container marks
(Matroska's and MP4's flags, a transport stream's pictures whose headers start one). It takes the
first and each shown at least `--interval` seconds (10) after the last one taken, resizes it to W
by H (H Melete's even height unless `--height` says) with ffmpeg's default cubic, widens it to
full range, and tiles it into sheets of `--columns` by `--rows` (10 by 10), written as
`DIR/0.jpg`, `1.jpg`… by `pieria-jpeg` at T.81's example tables scaled to 40 percent. It prints
Melete's index as JSON: `width`, `height`, `columns`, `rows`, `sheets`, `times` (seconds, counted
as `showinfo` counts them: from the file's start, or a transport stream's video start), and the
`decoder` used. Pictures shown before the file's start, which an MP4 edit list leaves out, are
never taken. Decided 2026-12-29: previews are upright, and their sizes those of the upright picture,
where the file's display matrix turns it (`picture-turning.md`). Status 5 means no keyframe could be decoded, as Melete refuses ffmpeg's previews
then; status 2, sheets over 65535 pixels a side (JPEG's most) or whose planes would take more than
128 MiB, refused before anything is decoded. The cap is the sheets' own, not
`Limits::max_allocation` (64 MiB, which is for what a
file can make large): it holds a 10×10 sheet of 640-wide pictures of portrait 4K video, 640×1138
each, 6400×11380 in all and about 109 MB, the largest Melete asks for.

MPEG-2 and AV1 keyframes the interval passes over aren't decoded at all: each decodes alone
and they come out in the order they go in. H.265 and H.264 keyframes are all decoded, as
ffmpeg's are: fed alone, ten seconds apart, the order counts of open-GOP I-pictures can wrap
between them and put pictures out of order (seen on three H.264 files); between neighbouring
keyframes an encoder keeps them in range. Where the decoder can leave a picture's samples on the
GPU (VA-API's, through `set_wanted`), those the interval passes over aren't read out.

Why: Melete reads every video once for its previews, so the job is worth taking off ffmpeg, and
its index needs the same times to line up with playback. The scale of 40 matches ffmpeg's
`-q:v 5` in SSIM against the uncompressed pictures on film (`jpeg-encoder.md`). The sheets are
measured against ffmpeg's in the pull request that adds this.

Date: 2026-12-13
