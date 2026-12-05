Decision: `pieria-remux` copies a file's video and one audio track, frame for frame, into HLS
segments that start at chosen video keyframes, as Melete's copy job has ffmpeg do, and matches
ffmpeg's placement and times as observed (`docs/observations/remux-timing.md`): presentation
times on the file's timeline after Matroska's codec delay and MP4's edit list; decode times as
MP4 stores them, or for Matroska worked out from the frames held back; frames placed in
decode-time order, a segment starting at its keyframe. Inputs are Matroska and MP4, the only
files Melete copies from, as their index says where each keyframe is. A copy that starts at a
later segment reads from that keyframe's cluster or sample, and gives the segment exactly as a
copy from the start does. Where ffmpeg's own restart doesn't (open groups of pictures in
Matroska), Pieria follows ffmpeg's copy from the start. Matroska tracks whose laced frames have no
default duration, or whose timestamp scale isn't a whole fraction of a second, are refused, so the
host falls back to ffmpeg.

Why: Melete serves a session's segments from whichever copy made them, so a segment has to be the
same whether the copy started with the file or at a seek. ffmpeg's restart breaks that for open
groups of pictures; Pieria doesn't.

Date: 2026-12-05
