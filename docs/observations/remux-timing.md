# How ffmpeg times and splits a copy into HLS, as observed

Melete copies H.264 into MPEG-TS segments and HEVC into fMP4 segments with ffmpeg
(`-c copy -copyts`, a chunk per keyframe, chunks put together into segments that start at
keyframes about 6 s apart). `pieria-remux` puts the same frames into the same segments with the
same times. What ffmpeg does there isn't a format's rule but a program's behaviour, so it was
observed, with ffmpeg 9.0.2 run as a black box on Melete's command lines; ffmpeg's source wasn't
read.

## Files observed

The four files `crates/pieria-remux/tests/files/make.sh` makes, and an earlier set made the same
way at 24 fps: H.264 with B-frames held back two frames and closed groups of pictures, with AAC;
HEVC from x265 with B-frames and open groups of pictures (its default), with E-AC-3; each in
Matroska, and copied into MP4 by ffmpeg. Each was copied from the start, and from its second
segment as Melete restarts a copy after a seek (`-noaccurate_seek -ss` just past the keyframe,
copied audio decoded before the keyframe dropped). Every packet of every chunk was listed with
ffprobe and set beside what Pieria placed.

## Times

| What | Observed | Confirmed by |
|---|---|---|
| Presentation times | the file's own: Matroska's block times less the track's codec delay (AAC's encoder delay, 21 ms here, puts its first frame at -21 ms), MP4's sample times after the edit list | every frame of all 8 copies from the start |
| Matroska video's decode times | the n-th frame in decode order, from the R-th on (R the frames held back), gets the (n - R)-th smallest presentation time; the first R, at the start of the file, start R whole frames before the smallest, rounded to the file's milliseconds, and step by a frame rounded down to whole milliseconds (-83 and -42 ms at 24 fps, -67 and -34 ms at 30 fps, -167 and -84 ms at 12 fps); in a restart ffmpeg does the same before its first keyframe, where its copy from the start gives the presentation times above | every video frame of the Matroska copies, H.264 and HEVC; the first frames at 10 rates from 12 to 60 fps (`ts-audio-only.md`) |
| MP4's decode times | as stored | every video frame of the MP4 copies |
| In MPEG-TS | all times 1.4 s later (126000 ticks of 90 kHz) | every frame of the TS copies |
| In fMP4 | all times 10 s later, Melete's `-output_ts_offset`; video in ticks of 1/16000 s and audio of 1/48000 s for these files | every frame of the fMP4 copies |

Matroska's frames' times in milliseconds turn into 90 kHz ticks exactly (167 ms is 15030
ticks).

## Segments

A segment starts with the video keyframe shown at its start time. Frames go in decode-time order
across the two tracks, so audio decoded before the keyframe stays in the segment before it,
however late it's shown, and audio decoded from the keyframe's decode time on goes in the new
segment. In every copy from the start, each frame's segment matched: 24 video and 87 audio frames
in the first segment and 24 and 102 in the second for the H.264 files, 21 and 50, then 27 and
75, for the HEVC files. The order of audio and video frames inside a segment differs a little
from a strict decode-time order in ffmpeg's chunks, which doesn't change which segment a frame
is in.

## Restarting at a later segment

- **H.264, closed groups of pictures:** ffmpeg's copy from the second segment matched its copy
  from the start, frame for frame.
- **HEVC from MP4:** the same, given the keyframe's stored decode time as the point audio starts
  from, which is what Melete passes.
- **HEVC from Matroska, open groups of pictures:** ffmpeg's restart differs from its own copy from
  the start. It gives the open group's leading frames, shown before the keyframe but decoded after
  it, new times just after the keyframe's decode time (1.917063 s and 1.917125 s for frames shown
  at 1.833 s and 1.875 s, in the 24 fps file), and works the keyframe's decode time out from the
  keyframe alone (1.917 s, where the copy from the start has 1.792 s). Melete's audio cut, the
  keyframe less two frames, then drops four audio frames the copy from the start has in that
  segment.

Pieria's copy from a later segment reads from the keyframe's cluster or sample on and works its
decode times out from the frames from there, as ffmpeg does, but places and times every frame as
the copy from the start does: in all four files, its second segment from a restart equals its
second segment from the start, and in the HEVC Matroska file that is ffmpeg's copy from the
start, frame for frame.

## Copying from a transport stream

Observed with ffmpeg 9.0.2 on 2026-12-27, on generated files of H.264 or HEVC with AAC, AC-3, E-AC-3,
MP2, MP3 or AAC in LATM, one of them starting in the middle of a group of pictures and others with
three transport packets overwritten.

- Every frame keeps its time in the file, moved on by the muxer's 1.4 s in MPEG-TS. Audio is written
  frame by frame, however the source's packets cut it, and an audio frame decoded before a keyframe
  is in the segment before it, as in copies from other files.
- Pictures before the first keyframe are left out. The audio beside them is kept, in the first
  segment.
- In MPEG-TS the access units are the source's, delimiter and parameter sets included. In fMP4,
  H.264 samples keep both, and HEVC samples (`hvc1`) keep the delimiter and lose the parameter sets.
- AAC goes into fMP4 only with ffmpeg's `aac_adtstoasc` filter, which takes the ADTS headers off.
- Where packets were overwritten, ffmpeg's copy decoded to as many pictures and audio frames as
  Pieria's. In two of the six pictures hit in one file it also dropped one or two undamaged
  transport packets after the damage, which Pieria keeps, so those pictures and the ones predicted
  from them decode differently.
