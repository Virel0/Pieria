# ffmpeg's seek-bar previews and black frames, observed

Melete makes seek-bar previews with `-skip_frame nokey`, a `select` of one keyframe at least
10 seconds after the last one taken, `scale`, `showinfo` and `tile`, written as JPEG at
`-q:v 5` (`src/trickplay/making.rs`), and finds credits on black with `-ss`, `-t` and
`fps=1,scale=160:-2,format=gray,blackframe=amount=0:threshold=32` (`src/segments/ending.rs`).
What follows was learned from ffmpeg 9.0.2's output alone, as a black box, on clips made for it
(a frame's luma set to its number, or the share of its rows that are black set from its number,
so each output names the frame it came from) and on test encodes.

## Previews

- **Times.** `showinfo`'s `pts_time` counts from the file's start, the earliest time of any
  stream: an MP4 or Matroska file whose sound starts 2 s before its video gives its first
  keyframe at 2, and one without an edit list at 0.083. A transport stream counts from its video
  stream's own first time instead: with the sound 0.7 or 1.4 s earlier, or with the file cut
  mid-GOP so that frames come before the first keyframe, the times counted from the video's
  first frame.
- **Edit lists.** An MP4 cut with `-c copy` starts at the keyframe before the cut, which its
  edit list leaves out: ffprobe flags that packet as discarded, at −1.5 s in a cut from 1.5 s.
  No picture before the file's start is taken, and the interval counts from the first one at or
  after it: with keyframes at −1.5, 0.5, 2.5 and 4.5 s and an interval of 3 s, `showinfo` logged
  0.5 and 4.5.
- **Keyframes.** Every picture the container marks as a keyframe is decoded, open-GOP I-pictures
  with a recovery point included; the `select` then takes the first and each at least the
  interval after the last one taken.
- **Pictures and sheets.** `scale` to the size asked (an even height Melete works out), then
  limited-range video is widened to full range for the JPEG encoder: `yuv420p(pc)` in its log.
  `tile` fills a sheet left to right, top to bottom, the last sheet's tiles left over black (luma
  0, chroma 128).
- **Resizing** is Keys' cubic with a = −0.6 (an upscale ×2 of a single bright sample gave
  weights 0.872, 0.242 and −0.027 at 0.25, 0.75 and 1.75 samples), stretched by the ratio when
  shrinking (÷4 gave 0.101, 0.184, −0.014 and −0.022 at 2.5, 1.5, 6.5 and 5.5 samples), output
  sample `i` centred on source position `(i + ½) × ratio − ½`, in chroma too. Widening rounds
  luma to the nearest level and chroma down: an independent model of the resize with chroma
  rounded to the nearest came out half a level above ffmpeg's on average (SSIM 0.92 on flat
  chroma); rounded down, the same as ffmpeg's to within a level (SSIM 0.99999).
- **JPEG.** `-q:v 5` writes a JFIF 1.02 header, a comment naming the encoder, one quantization
  table for all three components (from 8 to 51), Huffman tables made for the picture (208 bytes
  where T.81's examples take 418) and 4:2:0 sampling.

## Black frames

- **Window.** `-ss S` counts from the file's start (the earliest time of any stream, in a
  transport stream too), and the frames' times count from there: a frame `S + 0.46 s` into the
  file is 0.46 s into the window. Matroska and MP4 are decoded from the keyframe before the
  start, and frames before it are dropped. A transport stream is entered at a keyframe at or
  after the start instead, so the window's first second or more goes missing (its first tick was
  1 where the keyframe came 0.53 s in). `-t L` keeps frames less than `L` seconds in.
- **One frame a second.** Tick `n` takes the last frame less than `n + ½` seconds into the
  window, a frame exactly `n + ½` in counting for tick `n + 1`; the first tick is the first
  frame's time rounded, and ticks run up to the last frame's end (its time plus its duration)
  rounded, that one left out: with frames to 3.4618 s at 24000/1001 frames a second, ticks 0 to
  3; to 4.4628 s, 0 to 4.
- **Size.** `scale=160:-2` makes 160 × `160 × height / width` rounded to the nearest even number,
  halves up: 66 for 1920×800 (66.67), 68 for 1920×804 (67.0), 90 for 1916×1076 (89.85).
- **Grey.** `format=gray` widens limited-range luma: grey `= round((Y − 16) × 255 / 219)`, for
  every level from 0 to 255 on flat frames, untagged or tagged BT.601 (`smpte170m`,
  `bt470bg`). Full-range luma is kept, but for a level of 32, which came out 31.
- **Grey of other matrices.** Frames tagged with another matrix (BT.709, BT.2020, SMPTE 240M,
  FCC) go through R'G'B' instead; only the matrix tag matters, not the primaries or transfer.
  ffmpeg versions differ here, so the reference is the one Melete pins, jellyfin-ffmpeg 8.1.3;
  ffmpeg n9.1 gave the same bytes on the test files, and 9.0.2 did not.
  - **The colour.** ffmpeg's R'G'B' of such a frame (`format=rgb24`) is the matrix's within a
    level, each kept within 0 to 255, and its grey is `round(0.299 R' + 0.587 G' + 0.114 B')` of
    that R'G'B' for 390 of 392 flat colours (9.0.2): BT.601's weights, whatever the frame's
    matrix. Flat Y 60 with Cb 90 came out 50, not 51; with Cr 90, 47.
  - **The order.** The conversion happens at the frame's own size, each sample taking the chroma
    sample over it, and the grey picture is resized after: on a 96×64 BT.709 clip enlarged to
    160×106, that order put 99.9% of samples within a level of 9.0.2's, against 76% for
    converting after resizing.
  - **The offset.** Resized, the grey comes out lower than that, by an amount that depends on the
    source's size: it grows overall with how far the picture shrinks, but not steadily. The mean
    over 24 flat greys from 30 to 214, shrunk to 160 wide, was 0.51 at the same size, 1.55 from
    320 wide, 2.01 from 640, 1.22 from 720×576, 1.13 from 800, 1.59 from 854×480, 1.72 from 960,
    2.30 from both 1280 and 1440, 4.26 from 1920, 3.80 from 2048 and 7.80 from 3840 (20 sizes in
    all, in `stills::grey`). Each mean is well pinned (the greys spread by about a level around
    it), so the dips aren't measurement noise. An earlier pass with 4 greys had 8 and 9 times
    apart (2.46, 2.21); with 24 they're equal, so that difference was noise. Sizes between two
    measured ones don't follow a line between them (720×576 against 1.57 from its neighbours,
    2048 against 4.53), so the model interpolates where it must and holds at 7.80 past 24 times,
    the largest measured: carried on as a line, 8K would be lowered 12.5 levels, and a 2-pixel
    width about 214, all black. 9.0.2 lowered every shrink by about 1.85 instead.
  - **How close the model comes.** Against 8.1.3's `pblack`: all 10 seconds measured of a 1080p
    demo clip tagged BT.709 (where luma alone is 4 points off every second), 6 of 7 of a 10-bit
    BT.2020 clip, and a dark BT.709 test clip shrunk by two within a point on all 25 seconds,
    10 of them to the point. Flat colours at their own size came within 2 levels (BT.709) and 1
    (BT.2020). Enlarged pictures fit worst, at most 57% of samples to the level; `black-frames`
    shrinks anything wider than 160.
- **Untagged grey, by version.** 8.1.3 widens untagged luma resized to 160×90 as
  `round((Y − 16) × 1.16445)` for 254 of 256 flat levels, as 9.0.2 does; at larger ratios the
  levels it gives stray by a level now and then, near 1920 wide by up to one level either way.
- **`blackframe`.** A sample is black when it's below the threshold (31 of a flat frame was, 32
  and 33 weren't); `pblack` is the share of black samples in whole percent rounded down (79.8%
  gave 79, 80.0% gave 80), and `amount=0` reports every tick.

## Open

- **H.265 frame dropping.** Leaving H.265's sub-layer non-reference pictures (`TRAIL_N` at
  temporal ID 0, one sub-layer) out of `black-frames`' decoding should change nothing by the
  spec, but through VA-API it moved 33 of 149 seconds of one x265 film by a point or more and
  flipped one flag. Not found why; H.265 keeps every frame.
- **One MP4 copy.** Sintel's MP4 matched ffmpeg's `pblack` to the point on 179 of 222 seconds,
  where its Matroska and transport stream copies matched 214 and 212, with every flag the same.
  Its keyframe times are ffmpeg's, it carries no colour tag, and a share-coded H.264 clip in MP4
  matched every second; not found why.

