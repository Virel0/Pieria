# libass, as ffmpeg's `ass` filter draws, observed

`pieria-ass` draws ASS subtitles to look as libass draws them (`docs/decisions/ass-rendering.md`).
What libass does was found from its output alone: ffmpeg 8.1.3 with libass 0.17.5 (HarfBuzz
and FriBidi), drawing hand-written scripts with the Lato fonts in
`crates/pieria-ass/tests/files/fonts` on black frames, the frames read as raw RGB and measured:
the box of the pixels drawn, their sum, their centre, and the coverage along single rows. No
renderer's code was read.

## Sizes and places

- **Font size** is the height of the face's line: the face is drawn at size × units per em ÷
  (OS/2 Windows ascent + descent) pixels per em. Lato's line is 1974 + 426 units on an em of
  2000, so size 100 draws a capital H (1433 units) 59.7 pixels high, as measured, not 71.7.
- **Lines** are as high as the size; the first baseline is the face's ascent below the top of
  the text. Bottom-aligned text has its last line's descent on the margin; middle-aligned text
  is centred in the frame.
- **Scaling** from the script's frame to the video's is separate across and down for positions,
  margins and `\pos`, but glyphs scale by the height alone: a script at 384×288 drawn at 640×360
  places `\pos(100,200)` at (166.7, 250) and draws its letters as wide as a 640×360 script would.
- **Outlines and shadows** with `ScaledBorderAndShadow: yes` scale across and down separately,
  so the outline is an ellipse when the two frames' shapes differ: an outline of 10 at 384×288
  on 640×360 was 17 pixels wide at the sides and 12 to 13 above and below. With `no` they are in
  the video's pixels, 10 all round.
- **Kerning** is off: "To" was drawn as wide as "T" and "o" apart. Turning it on moved later
  words by up to 2 pixels at size 32.

## Drawing

- **Outline** is drawn under the fill, but with the glyph cut out of it: with a clear fill
  (`\1a&HFF&`) the letters show the background inside a ring, and a see-through fill doesn't
  show the outline through it.
- **Shadow** is the outlined shape moved by the shadow distance (across and down scaled
  separately), whole under an opaque or see-through fill. Under a wholly clear fill it is the
  ring's shadow only, and without an outline there is no shadow at all.
- **Bold** for a face that has none makes each glyph 1/64 of its pixels per em wider and
  taller, growing to the right and up from a fixed left and bottom edge, without changing the
  advance: the sum of an emboldened I grew by 18 to 19 % at every size from 20 to 320, and its
  box by about that 1/64 on the right and top only.
- **Italic** for a face that has none slants each glyph by 0.34 of its height above the
  baseline (about 18.8°), measured from the centres of rows of an I at sizes 100 and 200
  (0.339 and 0.341).
- **After italic text,** upright text moves on by how far the last italic glyph reaches past its
  advance: with Noto Sans at size 100 (65.8 pixels per em), an upright H after a slanted H moved
  9 pixels, after a slanted l 11, T 15, o 5, g 7 and a full stop 0, each within a pixel of the
  slanted outline's rightmost point less the advance (9.5, 11.4, 15.3, 4.5, 6.4, below 0); 19 at
  size 200. Spaces at the end of the italic text don't change it (`{\i1}H  {\i0}H` moved 10),
  and nothing moves between italic glyphs or at a change of colour or weight within italic text.
  A face with its own italic does the same with its unslanted outline: Lato Italic's f, which
  reaches 4.6 pixels past its advance at size 100, moved the upright H after it by 4.5.

## Lines and events

- **Fitting:** a line fits when its ink does, from its first glyph's ink to its last one's,
  not counting the blank either side: forty Noto Sans H's at size 30 in two words, 590.5
  pixels of advances and 586.6 of ink, stayed on one line with 588 pixels between the margins
  and wrapped with 586.
- **Wrapping:** with WrapStyle 0 a long line is broken at the last space that fits, then words
  move down while that brings neighbouring lines closer in width: a line of short words was
  split into two lines within a pixel of each other's width, the lower one taking a word that
  a rule keeping the upper line wider would have left above. WrapStyle 3 drew every test line exactly as 0 did
  (identical pictures). WrapStyle 2 doesn't wrap; 1 breaks at the end of the line.
- **Collisions:** a bottom-aligned event that would overlap one already showing moves up, a
  top-aligned one down, and each keeps its place until it ends; a new event takes a place freed
  by one that ended. Events are kept apart by their outline width: with an outline of 2,
  stacked one-line events of size 28 had baselines 32 pixels apart.
- **Bidirectional text:** an override (U+202E) around text in one style was reversed as
  UAX #9 says. Two cases were drawn differently from UAX #9, and Pieria follows UAX #9 there
  (its tests check the order):
  - an override running across a change of style: libass reversed only the part before the
    change, drawing `desreveR in yellow` where UAX #9 gives `wolley ni desreveR`;
  - brackets and digits inside a right-to-left embedding (U+202B): libass drew
    `(one) 23 [four]` as `[one) 23 [four)`, where UAX #9 (rules W7 and N0) gives
    `23 [four] (one)` with the brackets around "one" mirrored.

## Scores

`crates/pieria-ass/tests/libass.rs` draws each test script half a second into each second, lays
the pictures on a black frame, and scores the part of the frame either renderer draws on (plus 8
pixels) with SSIM, the Gaussian window of `pieria-quality`, both frames turned into 4:2:0 YCbCr
the same way. Every frame must score at least 0.90. In development, the differences a viewer
would notice scored well below that: a word wrapped onto the wrong line 0.51, kerning libass
leaves off 0.68, events stacked without libass's gap 0.70 to 0.76. What is left scores 0.90 to 0.99: edges about a quarter of a pixel apart
(`tiny-skia` places edges in quarter pixels across) and outlines about 0.2 pixels thinner on
each side than libass's.

| Script | Frames | Lowest | Mean |
|---|---|---|---|
| styles | 11 | 0.9403 | 0.9724 |
| tags | 15 | 0.9689 | 0.9856 |
| wrap, WrapStyle 0 | 3 | 0.9540 | 0.9618 |
| wrap, WrapStyle 1 | 3 | 0.9497 | 0.9643 |
| wrap, WrapStyle 2 | 3 | 0.9055 | 0.9474 |
| wrap, WrapStyle 3 | 3 | 0.9540 | 0.9618 |
| collide | 6 | 0.9875 | 0.9926 |
| bidi | 2 | 0.9848 | 0.9865 |
| converted | 4 | 0.9399 | 0.9781 |

The same scripts drawn with Noto Sans alone, Pieria's built-in font, against libass shown
only that font (`noto-*.png`):

| Script | Frames | Lowest | Mean |
|---|---|---|---|
| styles | 11 | 0.9309 | 0.9760 |
| tags | 15 | 0.9632 | 0.9868 |
| wrap, WrapStyle 0 | 3 | 0.9859 | 0.9888 |
| wrap, WrapStyle 1 | 3 | 0.9866 | 0.9899 |
| wrap, WrapStyle 2 | 3 | 0.9737 | 0.9842 |
| wrap, WrapStyle 3 | 3 | 0.9859 | 0.9888 |
| collide | 6 | 0.9939 | 0.9966 |
| bidi | 2 | 0.9858 | 0.9893 |
| converted | 4 | 0.9818 | 0.9883 |

Before text after italic text was moved on, the two Noto frames with synthetic italic followed
by upright text scored 0.56 and 0.57, and before lines were fitted by their ink one Noto line of
WrapStyle 1 kept a word libass moved down, 0.71. With Lato, the frame of tags with italic text
then upright text rose from 0.9730 to 0.9913; no other Lato frame changed.

The lowest, the unwrapped line of WrapStyle 2, runs off both sides of the frame; its letters
drift from libass's by up to 2 pixels along the line, Pieria's line a little wider (about 0.4 %),
for a reason not found.

## No font found

- **Fonts folder only:** with a script's family in no font fontconfig knows and the only other
  font given through the `ass` filter's `fontsdir`, libass drew nothing ("failed to find any
  fallback"): fonts given that way are found by name only.
- **Fontconfig's fonts:** with fontconfig shown one folder holding only Noto Sans Regular (a
  configuration of that one `dir`) and no `fontsdir`, libass drew every family the test scripts
  name (Lato, at 400 and 700, upright and italic) with Noto Sans, made bolder and slanted where
  asked, which is what `noto-*.png` in `crates/pieria-ass/tests/files` record.
