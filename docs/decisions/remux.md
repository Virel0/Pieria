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
host falls back to ffmpeg. A start that isn't the time of a keyframe the copy meets fails the
copy (status 5), its list not marked ended, as the host waits for every segment its starts name
(`docs/decisions/ts-audio-only.md`).

`pieria remux` writes the segments into a folder as Melete's copy job expects them, with every
packet's times, size and bytes equal to ffmpeg's copy (ffprobe's listing) apart from the
containers' own framing:
- H.264 into MPEG-TS (`seg{n}.ts`) and HEVC into fMP4 (`init.mp4`, `seg{n}.m4s`) unless
  `--format` says otherwise, as Melete chooses; `pieria-ts`'s and `pieria-fmp4`'s writers make
  the bytes. A segment holds one fragment, or one run of transport packets, per keyframe, as
  ffmpeg's chunks put together do.
- fMP4 keeps an MP4 source's time scales and writes a Matroska source's video in 90 kHz ticks,
  which hold its milliseconds exactly, and its audio in its sample rate. Times can't go below
  zero there, so a copy whose audio starts before zero needs Melete's 10 s `--offset-ms`.
- Each segment is written under a temporary name and renamed once whole, and `segments.m3u8`
  lists the finished ones in HLS's form, ending with `#EXT-X-ENDLIST`, so a host can follow
  the copy as it follows ffmpeg's playlist. Neither is synced to disk: a copy that's cut short
  is made again.
- Frames' buffers are handed back to `pieria_core::buffers` once written and reused for the
  next frames read, and the writers reuse their output buffers: the static Linux build's
  allocator otherwise maps every large buffer afresh, which made the copy slower than ffmpeg's.

A segment made by Pieria and one made by ffmpeg don't share an init segment (time scales and a
few header fields differ), so a host should make all of one session's segments with the same
tool.

Why: Melete serves a session's segments from whichever copy made them, so a segment has to be the
same whether the copy started with the file or at a seek. ffmpeg's restart breaks that for open
groups of pictures; Pieria doesn't.

Date: 2026-12-07
