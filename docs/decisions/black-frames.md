Decision: `pieria black-frames FILE [STREAM] [--start S] [--length L]` measures each second of
a window the way Melete's `fps=1,scale=160:-2,format=gray,blackframe=amount=0:threshold=32`
with `-ss S -t L` does (`docs/observations/stills.md`), and prints every second's `t` and
`pblack` as JSON. The window starts S seconds after the file's start; its frames are decoded from
the last keyframe at or before it (Matroska's cues, MP4's sync samples, a transport stream read
from its start), those before it or L seconds or more in left out. Second `n` is measured on the
last frame less than `n + ½` seconds in (the one before where none is), from the first frame's
second up to the last frame's end rounded, less one. The frame is resized to `--width` (160) by
an even height, with ffmpeg's default cubic, widened to full-range grey, and `pblack` is the
share of samples below `--threshold` (32) in whole percent, rounded down.

Three differences are kept on purpose. A transport stream is decoded from the keyframe before the
start, as ffmpeg does for Matroska and MP4, where ffmpeg enters it at a keyframe after the start
and leaves the window's first seconds out. A full-range picture's grey is its luma as it is,
where ffmpeg turns a level of 32 into 31. And grey is always the picture's luma, where ffmpeg
re-weighs coloured pixels of BT.709 and BT.2020 pictures with BT.601's weights: black on screen
is what luma measures, and black or grey pixels are the same either way.

Frames are read 16 ahead of the decoder, so that the times of those after a frame are known
when it's fed and when its picture comes out. A frame no other is decoded from (H.264's with
`nal_ref_idc` 0, MPEG-2's B-pictures) that can't be a second's last isn't decoded at all, and VA-API's decoders
(`set_wanted`) read out only the pictures that may be a second's last. A picture they don't read
is waited for only before its surface is decoded into again: waiting for none of them made a
VA-API driver fail later waits. H.265's sub-layer non-reference pictures of the top sub-layer
should be as safe to leave out, but leaving them out moved the seconds measured on one x265
file through VA-API (33 of 149 values, one flag), for a reason not yet found, so H.265 keeps
every frame.

Why: Melete looks for credits on black at the end of every episode and film, and the seconds it
flags must stay the same when Pieria answers instead of ffmpeg. Reading every frame back from the
GPU made the job four times slower than ffmpeg's on a low-power machine, and waiting for every
frame still slower than ffmpeg's there; leaving out what isn't looked at made it faster on 1080p
films.

Date: 2026-12-13
