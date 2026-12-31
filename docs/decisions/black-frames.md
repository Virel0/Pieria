Decision: `pieria black-frames FILE [STREAM] [--start S] [--length L]` measures each second of
a window the way Melete's `fps=1,scale=160:-2,format=gray,blackframe=amount=0:threshold=32`
with `-ss S -t L` does (`docs/observations/stills.md`), and prints every second's `t` and
`pblack` as JSON. The window starts S seconds after the file's start; its frames are decoded from
the last keyframe at or before it (Matroska's cues, MP4's sync samples, the keyframes of an AVI
file's index, ASF's index, a transport stream read from its start), those before it or L seconds or more in left out. Second `n` is measured on the
last frame less than `n + ½` seconds in (the one before where none is), from the first frame's
second up to the last frame's end rounded, less one. The frame is resized to `--width` (160) by
an even height, with ffmpeg's default cubic, turned to full-range grey as ffmpeg's
`format=gray` turns it, and `pblack` is the share of samples below `--threshold` (32) in whole
percent, rounded down. Decided 2026-12-29: a frame its file's display matrix turns is turned before
it's measured, as ffmpeg turns it (`picture-turning.md`). Decided 2026-12-13: the flags (`pblack` of 80 or more, Melete's cut-off)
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
Matroska or MP4 configuration names it, MPEG-2's and MPEG-4 Part 2's B-pictures, AV1's shown frames stored in no
reference slot) that can't be a second's last isn't decoded at all. AV1's are told by reading every
frame header in turn (decided 2026-12-27); streams with frame ids, which count on from one frame to
the next, are decoded whole, as is what follows a unit that doesn't read. The highest H.265 sub-layer is the most any sequence parameter set of the
configuration allows; from the first frame that shows more (an in-band sequence parameter set
allowing more, or one that doesn't read, or a picture above it), as a later coded video sequence
can, nothing more is left out, since a picture of the old highest sub-layer may then be referred
to from above. VA-API's decoders (`set_wanted`) read out only the pictures that may be a
second's last, and the processor's AV1 decoder writes only those out as NV12 or P010
(decided 2026-12-28). A picture they don't read is waited for only before its surface is decoded into
again: waiting for none of them made a VA-API driver fail later waits. A leading picture of an
open GOP left out before decoding takes a time from before the first keyframe fed, the earliest,
as one the decoder leaves out does: taking its own instead, while the decoder had already taken
that one for a leading picture it left out, kept one leading time waiting and moved every later
picture's time by a frame or two (33 of 149 seconds of an x265 film, one flag), which is why
H.265's frames were all decoded at first.

H.264 decoded on the processor also leaves out the end of each group of pictures that nothing
measured needs (decided 2026-12-14): every frame after the last one that may be a second's last
before an IDR picture, reference frames too. An IDR picture marks every picture before it unused
for reference (ITU-T H.264, 8.2.5.1) and, unless it sets `no_output_of_prior_pics_flag`, puts out
the pictures waiting before itself (C.4.4) whether the frames between were decoded or not, so
nothing measured changes. A frame is left out so only where that is certain from the frames read
ahead: the IDR picture is among them, or no frame is fed after them (the window's end), none of
the frames before it may be a second's last, and each holds only slices of non-IDR frame
pictures (frames or MBAFF frames) and units the decoder passes over. A field picture pairs with the picture
before or after it, and leaving one out would leave the other unpaired; a parameter set or a data
partition changes what the decoder does next; a frame shown before the first keyframe fed takes
its time as a leading picture does; an IDR picture setting `no_output_of_prior_pics_flag` drops
the pictures waiting, which leaving frames out changes; a header that doesn't read can't be
judged. Any of them keeps the frames before it decoded. An I picture that isn't IDR (an open
GOP's keyframe, a recovery point) is no end, as later pictures may predict across it: it is
left out like any other frame between the last one measured and a later IDR picture, and kept,
with the frames before it, where a picture after it up to the IDR picture (an open GOP's
B-frames, decoded after it and shown before it) may be measured. VP9 decoded on the processor ends its
groups at key frames the same way (decided 2026-12-28): a key frame is stored in every reference
slot and resets what one frame leaves to the next, and no picture waits past it. The frames left
out are chunks that show one frame each and whose headers read. The decoders
on GPUs keep buffers of their own and decode every reference frame as before. As with frames no
other is decoded from, a frame the decoder would refuse (an SP slice, slice groups) or that is
damaged may be among those left out, where the job then measures what it would otherwise have
failed on.
Over 300 s of 1080p with a key frame every 2 s, the job took 20 % less time on a 4-core x86-64
machine (36.7 s to 29.4 s) and 21 % less on aarch64 (9.0 s to 7.1 s); with x264's default
interval of about 10 s, 3 % and 4 % less, the frames left out being at most the 16 read ahead
before each IDR picture.

The frames chosen are measured on a thread of their own while the next are decoded, at most two
waiting, and only their luma is copied where their grey needs no more. A tagged frame's R'G'B'
grey is worked out a row at a time, from tables of each level's share made with the same sums,
and resized across on up to `--threads` threads (one for MPEG-2 and MPEG-4 Part 2, whose decoding threads keep the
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
