Decision: `pieria keyframes` lists an AVI video stream's keyframes and `pieria remux` copies
its H.264 or HEVC with MP3, AC-3 or AAC audio into the HLS segments it writes for Matroska and
MP4, MPEG-TS or fMP4.

AVI stores no presentation times, only each stream's frames in decode order. For H.264, Pieria
works them out from the picture order counts (ITU-T H.264, 8.2.1) as the decoded picture
buffer's output process puts frames out (C.4.5.3): a frame is held until as many more have
come as the sequence parameter set says may be reordered (`max_num_reorder_frames`, else the
buffer's size), then the held frame with the lowest count goes out, at the earliest decode time
no frame has taken; an IDR picture, or one that resets the counts, first puts out every frame
held. Decode times then come from the presentation times as for Matroska (the n-th frame
decoded at the (n - R)-th earliest presentation time, R the frames that may be reordered), so
none is shown before it's decoded, even after dropped frames, and fMP4 and MPEG-TS take the
stream as it is. HEVC's are worked out the same way from its picture order counts (ITU-T
H.265, 8.3.1), frames held as many as `sps_max_num_reorder_pics` says may be reordered (C.5.2),
and every frame held put out first by an IRAP picture that starts a coded video sequence: an
IDR or BLA picture, or a CRA picture first in the copy or after an end of sequence or of the
bitstream, wherever in a frame that end comes. A copy
holding more than 64 frames for their times fails rather than grow. Other video is shown when
it's decoded.

Update 2026-12-28: MPEG-4 Part 2, for `transcode` and the jobs that decode pictures, is timed by its
frames' types, the only order it has: a B-frame is shown before the reference frame decoded just before
it, at its own decode time less a frame, and a reference frame at the earliest time left once the next
one comes. A chunk that holds several frames is taken apart first (`pieria_avi::Unpacker`): it keeps the
first, and the others take the chunks after it that hold no picture, those of no bytes or of a picture
marked not coded, which encoders write in their place. A lone chunk of that kind stays where it is, as the
frame repeated that it is.

Matroska files made from AVI hold such chunks as they were (`V_MS/VFW/FOURCC` with one of MPEG-4 Part 2's
codes), mostly with a timestamp for each in decoding order. `pieria_remux::ShownOrder` takes their packed
frames apart too, and goes by the timestamps themselves for the order: where a B-frame's is before that of
the reference frame stored before it, both are presentation times and stay; where it isn't, both are worked
out as for AVI, from the timestamps in place of the chunks' places.

A keyframe shown before every frame decoded after it (an H.264 IDR picture, an
HEVC IDR or BLA picture without leading pictures) is shown at its decode time; any other is
shown where a copy starting at it puts it out, so the times `pieria keyframes` lists are those
`pieria remux` starts segments at. A copy from an HEVC CRA keyframe leaves out its RASL
pictures, which are shown before it. Listing keyframes reads only the keyframes, and of H.264's
and HEVC's only the first 4 KiB, where the first slice starts. Where a keyframe's time needs the
order, the order starts from the same parameter sets a copy starts from
(`pieria_avi::parameter_sets`): the stream's setup data when it holds every kind, else those
before the first keyframe's slice, as encoders that write no setup data leave them; so a later
keyframe without sets of its own is still timed by its picture order counts. A copy from a
later keyframe leaves out frames shown before it, and takes the audio shown from the keyframe
on, from the first such chunk, which a file may store before the keyframe's. Audio keeps the times AVI stores, which already
count its samples. `idx1`'s keyframe flags are trusted as they are, and MP3 stored at a set
number of bytes a sample (a sample size of 1) is timed by its bytes, whether or not chunks end
on frames.

H.264's and HEVC's frames, Annex B in AVI, are copied with each NAL unit after a 4-byte length,
and their configuration records are written from those parameter sets: H.264's first sequence
and picture parameter sets; HEVC's first picture parameter set, with the sequence parameter set
it names and the video parameter set that one names; laid out as
`docs/observations/avc-hevc-configuration-records.md` records: byte for byte the records
ffmpeg writes for the same sets, HEVC's with an `hvc1` sample entry. Into MPEG-TS, HEVC is
written as `docs/decisions/ts-writer.md` says. AAC needs its
AudioSpecificConfig in the stream's format; AC-3's record comes from its first frame.

Not copied: MPEG-4 Part 2, Motion JPEG and other video, which neither MPEG-TS nor fMP4 segments
take here, and copies into Matroska or a whole MP4
file, which Pieria doesn't write. ffmpeg stays the fallback for those.

Why: Melete copies a film's video into HLS segments rather than converting it where the codec
allows, and AVI's H.264 and HEVC are such cases. ffmpeg's own copies of these files fail: into
MPEG-TS it stops because the frames have no presentation times, and into fMP4 it gives every
frame its decode time as its presentation time, using about 5 GB of memory on a 1.8 GB H.264
file. Working the times out from the counts shows the frames in the order ffmpeg's decoder
shows them.

Date: 2026-12-10
