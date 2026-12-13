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
  every level from 0 to 255 on flat frames, untagged or tagged BT.601. Full-range luma is kept,
  but for a level of 32, which came out 31. Frames tagged with the BT.709 or BT.2020 matrix go
  through R'G'B' instead: coloured pixels come out with BT.601's luma weights on the R'G'B'
  their own matrix gives (flat Y 60 with Cb 90 gave 50, not 51; with Cr 90, 47), which 8 of 12
  flat colours fitted exactly; grey pixels are as above. On one 1080p sample tagged BT.709,
  ffmpeg's `pblack` was 75 every second where the luma gives 71, and on one of its frames
  taking the tag away alone moved ffmpeg's from 72 to 71.
- **`blackframe`.** A sample is black when it's below the threshold (31 of a flat frame was, 32
  and 33 weren't); `pblack` is the share of black samples in whole percent rounded down (79.8%
  gave 79, 80.0% gave 80), and `amount=0` reports every tick.
