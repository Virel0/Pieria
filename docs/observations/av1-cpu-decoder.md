# Where dav1d and ffmpeg were seen to differ from Pieria's AV1 decoder

`pieria-av1dec` is tested by comparing every frame with dav1d's
(`docs/decisions/av1-cpu-decoder.md`). On every stream an encoder made, and on every crafted
stream but the narrow ones below, the two give the same samples. This note records that place,
a rule SVT-AV1 breaks, and two things about the tools used to compare that shaped the tests. All of it
was seen from outside: neither dav1d's nor ffmpeg's source was read, so what they do inside
is not known, only what they put out.

## Method

Streams came from SVT-AV1 4.2.0 and from the crate's test-only writer (`src/craft.rs`), which
codes random syntax elements under random headers. Each was decoded by dav1d 1.5.4 (its own
command line, to planar samples, with film grain and with `--filmgrain 0`) and by Pieria. The
committed streams' CRCs come from ffmpeg 9.0.2 with its libdav1d decoder.

## Superres frames coded less than 16 samples wide

The specification gives a superres frame's coded width as
`(UpscaledWidth * 8 + SuperresDenom / 2) / SuperresDenom` (5.9.8), with no least width there.
Annex A asks for a `FrameWidth` of at least 16 at every numbered level, so only a stream at the
unbounded level, 31, can hold a narrower frame and conform.

On crafted streams with such a frame, dav1d's output is what these rules give:

- The coded width is `max(formula, min(16, UpscaledWidth))`.
- `allow_intrabc` is read, and `AllLossless` set, by `use_superres`, not by whether the coded and
  upscaled widths differ.
- Nothing is upscaled where the two widths are equal.

With them in Pieria and in the test writer, 399 of 399 crafted streams match, 352 of them with
superres, at upscaled widths of 8 to 31; with the specification's formula, 143 of 200 differ.

Pieria keeps to the specification's formula: SVT-AV1 made no such frame in any stream tried, and
which reading other decoders share is not known. The crafted streams compared with dav1d use
superres only at coded widths of 16 and more; narrower frames are checked by a unit test against
the process's formula (`src/superres/tests.rs`).

## Frames larger than the sequence's largest

A frame may not be larger than the sequence header's `max_frame_width_minus_1` and
`max_frame_height_minus_1` say (6.8.4). SVT-AV1 breaks that with superres at a size that isn't a
multiple of 8: it codes 66x50 as 72x56, and leaves 66x50 in the sequence header. dav1d puts out
the frames at their own size, and so does Pieria's processor decoder.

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
