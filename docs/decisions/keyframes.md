Decision: `pieria_probe::keyframes`, and `pieria keyframes FILE [STREAM]`, list every keyframe
of a video stream with its presentation time, its decode time where the container stores one,
and the stream's frame rate and reorder count (`Video::reorder_frames`, ffprobe's
`has_b_frames`), so a host can work decode times out where none are stored, as Melete does for
Matroska. The times are on the file's own timeline, the same as `Report::start_ns`.
- Matroska: the stream's cue points, or a walk of the clusters when it has none. A muxer that
  cues only some keyframes leaves the others out (8 of 508 in one sample file).
- MP4 and QuickTime: the sync samples in the tables and in fragments, through the track's edit
  list as Apple's QuickTime File Format describes it.
- Transport streams, which have no index: a walk of the whole file. A keyframe is a PES packet
  its transport packet marks as a random access point, or whose data starts one by the codec's
  own headers, as Blu-ray's streams mark none: an IDR slice or SEI recovery point (ITU-T H.264,
  tables 7-1 and D.1.8), an IRAP picture (ITU-T H.265, table 7-1), or an MPEG-2 I-picture
  (observed, `docs/observations/mpeg2-video.md`). Times are counted on from the file's start
  across the 33-bit clock's wrap.

Where an MP4 track's composition offsets go below zero, ffmpeg moves its times to keep each
frame's decode time no later than its presentation time: Apple's files get decode times earlier
by the largest negative offset (83 ms in a test file), and fragmented files with signed offsets
get presentation times later by it (42 ms). Pieria gives the file's own times, so a host
comparing with ffprobe must allow for that shift.

ffmpeg also flags as keyframes, in MP4, pictures the sync samples leave out: in a public 720p
H.264 encode, 22 non-IDR pictures made only of I-slices, on top of the 143 sync samples. Pieria
keeps to the sync samples, the encoder's own list, which it reads without touching the media
data. A file ffmpeg remuxes to a transport stream marks all 165 as random access points, and
Pieria lists all 165 there.

Why: Melete cuts copied video at keyframes and needs their times on one timeline with the
file's start. Listing them from the index is what makes it fast: on every sample file and test
file checked, the lists matched ffprobe's keyframe packets, apart from the cases above, in about
3 ms for indexed files and 17 to 48 ms for 150 to 520 MB Blu-ray streams read from memory.

Date: 2026-12-05
