# Where dav1d and ffmpeg were seen to differ from Pieria's AV1 decoder

`pieria-av1dec` is tested by comparing every frame with dav1d's
(`docs/decisions/av1-cpu-decoder.md`). On every stream an encoder made, and on every crafted
stream but the kind below, the two give the same samples. This note records the one place
they don't, and two things about the tools used to compare that shaped the tests. All of it
was seen from outside: neither dav1d's nor ffmpeg's source was read, so what they do inside
is not known, only what they put out.

## Method

Streams came from SVT-AV1 4.2.0 and from the crate's test-only writer (`src/craft.rs`), which
codes random syntax elements under random headers. Each was decoded by dav1d 1.5.4 (its own
command line, to planar samples, with film grain and with `--filmgrain 0`) and by Pieria. The
committed streams' CRCs come from ffmpeg 9.0.2 with its libdav1d decoder.

## Superres frames coded less than 16 samples wide

The specification gives a superres frame's coded width as
`(UpscaledWidth * 8 + SuperresDenom / 2) / SuperresDenom` (5.9.8) and upscales it by one
process whatever its width (7.16); it sets no least width. On crafted streams with a
superres frame whose coded width by that formula is under 16 samples, dav1d's frames differ
from Pieria's: 9 streams of the first 120 crafted with superres allowed at any width.

- On the two of them whose upscaled width was above 16 (29 samples coded as 15, and 18
  coded as 9), Pieria's output equals dav1d's when the upscaling is done as if the coded
  width were 16. The blocks are the same either way: 9 to 16 samples make the same number of
  4x4 block columns.
- Seven had an upscaled width of 8 or 16. Six of them were tried under that change, and
  their outputs stay different.
  If dav1d takes such a frame as not using superres at all, it would also read the header's
  next fields otherwise than the specification does (`allow_intrabc` is present only without
  superres), which would explain it; this was not pinned down.

SVT-AV1 made no such frame in any stream tried, and no second decoder was at hand for them,
so which reading other decoders share is not known. Pieria keeps to the specification's
text. The crafted streams compared with dav1d use superres only at coded widths of 16 and
more; narrower frames are checked by a unit test against the process's formula
(`src/superres/tests.rs`).

## ffmpeg's P010 of odd-width frames

For a ten-bit 4:2:0 frame of odd width, ffmpeg's conversion from planar samples to P010
(`-pix_fmt p010le`) writes zero for the last chroma column, where the planar frame it starts
from holds the same samples as dav1d's own output. Seen on a 33x17 crafted stream; NV12 from
8-bit frames of the same size holds the column. The committed ten-bit colour streams have
even widths for that reason.

## ffmpeg's monochrome frames

ffmpeg changes the range of a monochrome frame's samples when it converts it to a format with
chroma, so the committed monochrome streams' CRCs are of their luma alone
(`crates/pieria-av1dec/tests/files/make.sh`).
