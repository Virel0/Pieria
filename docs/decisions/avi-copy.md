Decision: `pieria keyframes` lists an AVI video stream's keyframes and `pieria remux` copies
its H.264 with MP3, AC-3 or AAC audio into the HLS segments it writes for Matroska and MP4,
MPEG-TS or fMP4.

AVI stores no presentation times, only each stream's frames in decode order. For H.264, Pieria
works them out from the picture order counts (ITU-T H.264, 8.2.1) as the decoded picture
buffer's output process puts frames out (C.4.5.3): a frame is held until as many more have
come as the sequence parameter set says may be reordered (`max_num_reorder_frames`, else the
buffer's size), then the held frame with the lowest count goes out, at the earliest decode time
no frame has taken; an IDR picture, or one that resets the counts, first puts out every frame
held. Every frame is then decoded that many frames earlier than AVI stores it, so none is shown
before it's decoded, and fMP4 and MPEG-TS take the stream as it is. Other video is shown when
it's decoded. A keyframe that is an IDR picture is shown at its decode time; one that isn't is
shown where a copy starting at it puts it out, so the times `pieria keyframes` lists are those
`pieria remux` starts segments at. A copy from a later keyframe leaves out frames shown before
it. Audio keeps the times AVI stores, which already count its samples.

H.264's frames, Annex B in AVI, are copied with each NAL unit after a 4-byte length, and its
configuration record is written from the first sequence and picture parameter sets of its
setup data, or else of its first keyframe, laid out as
`docs/observations/avc-hevc-configuration-records.md` records. AAC needs its
AudioSpecificConfig in the stream's format; AC-3's record comes from its first frame.

Not copied: MPEG-4 Part 2, Motion JPEG and other video, which neither MPEG-TS nor fMP4 segments
take here, with MPEG-4 Part 2's packed B frames (DivX's packed bitstream) among them: they're
counted by `pieria_avi::frames_in_chunk`, not unpacked; HEVC, whose configuration record isn't
written from Annex B yet; and copies into Matroska or a whole MP4 file, which Pieria doesn't
write. ffmpeg stays the fallback for those.

Why: Melete copies a film's video into HLS segments rather than converting it where the codec
allows, and AVI's H.264 is such a case. ffmpeg's own copies of these files fail: into MPEG-TS
it stops because the frames have no presentation times, and into fMP4 it gives every frame its
decode time as its presentation time, using about 5 GB of memory on a 1.8 GB file. Working the
times out from the counts shows the frames in the order ffmpeg's decoder shows them.

Date: 2026-12-10
