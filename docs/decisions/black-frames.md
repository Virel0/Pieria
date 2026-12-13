Decision: `pieria black-frames FILE [STREAM] [--start S] [--length L]` measures each second of
a window the way Melete's `fps=1,scale=160:-2,format=gray,blackframe=amount=0:threshold=32`
with `-ss S -t L` does (`docs/observations/stills.md`), and prints every second's `t` and
`pblack` as JSON. The window starts S seconds after the file's start; its frames are decoded from
the last keyframe at or before it (Matroska's cues, MP4's sync samples, a transport stream read
from its start), those before it or L seconds or more in left out. Second `n` is measured on the
last frame less than `n + ½` seconds in (the one before where none is), from the first frame's
second up to the last frame's end rounded, less one. The frame is resized to `--width` (160) by
an even height, with ffmpeg's default cubic, turned to full-range grey as ffmpeg's
`format=gray` turns it, and `pblack` is the share of samples below `--threshold` (32) in whole
percent, rounded down. Decided 2026-12-13: the flags (`pblack` of 80 or more, Melete's cut-off)
must be ffmpeg's, so the grey follows ffmpeg's as observed: luma widened for untagged and
BT.601 frames, and for frames tagged with another matrix (BT.709, BT.2020, SMPTE 240M, FCC)
R'G'B' from that matrix at the frame's size, weighed with BT.601's luma weights, resized, then
lowered by an offset measured for 20 source sizes from the ffmpeg Melete pins
(jellyfin-ffmpeg 8.1.3), which other ffmpeg versions don't share (`stills::grey`). The offset
rises and falls with the ratio, so it's interpolated between measured sizes and held at its
last measured value (7.80, at 24 times) past them. The matrix is the one MPEG-2's sequence names, or the
probe's for other codecs. The model isn't exact: values
can be a point off ffmpeg's where many samples sit at the threshold.

Two differences are kept. A transport stream is decoded from the keyframe before the start, as
ffmpeg does for Matroska and MP4, where ffmpeg enters it at a keyframe after the start and
leaves the window's first seconds out. A full-range picture's grey is its luma as it is, where
ffmpeg turns a level of 32 into 31 and takes tagged full-range frames through R'G'B' too; no
full-range file was measured.

Frames are read 16 ahead of the decoder, so that the times of those after a frame are known
when it's fed and when its picture comes out. A frame no other is decoded from (H.264's with
`nal_ref_idc` 0, H.265's sub-layer non-reference pictures of the highest sub-layer where a
Matroska or MP4 configuration names it, MPEG-2's B-pictures) that can't be a second's last isn't
decoded at all. The highest H.265 sub-layer is the most any sequence parameter set of the
configuration allows; from the first frame that shows more (an in-band sequence parameter set
allowing more, or one that doesn't read, or a picture above it), as a later coded video sequence
can, nothing more is left out, since a picture of the old highest sub-layer may then be referred
to from above. VA-API's decoders (`set_wanted`) read out only the pictures that may be a
second's last. A picture they don't read is waited for only before its surface is decoded into
again: waiting for none of them made a VA-API driver fail later waits. A leading picture of an
open GOP left out before decoding takes a time from before the first keyframe fed, the earliest,
as one the decoder leaves out does: taking its own instead, while the decoder had already taken
that one for a leading picture it left out, kept one leading time waiting and moved every later
picture's time by a frame or two (33 of 149 seconds of an x265 film, one flag), which is why
H.265's frames were all decoded at first.

The frames chosen are measured on a thread of their own while the next are decoded, at most two
waiting, and only their luma is copied where their grey needs no more. A tagged frame's R'G'B'
grey is worked out a row at a time, from tables of each level's share made with the same sums,
and resized across on up to `--threads` threads (one for MPEG-2, whose decoding threads keep the
processors busy); every value is the same, bit for bit, as
working out the whole picture first gave.

Why: Melete looks for credits on black at the end of every episode and film, and the seconds it
flags must stay the same when Pieria answers instead of ffmpeg. Luma alone was off by 4 points on
every second of a BT.709 demo clip against Melete's ffmpeg; the model gave its value on each. Reading every frame back from the
GPU made the job four times slower than ffmpeg's on a low-power machine, and waiting for every
frame still slower than ffmpeg's there; leaving out what isn't looked at made it faster on 1080p
films. On smaller pictures it was still up to 76% slower there, as the grey was worked out
between decodes and H.265 decoded every frame; measuring on its own thread and leaving out
H.265's non-reference pictures made every one of 21 test files at least as fast as ffmpeg's
there, with the same values as before.

Date: 2026-12-13
