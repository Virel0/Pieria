Decision: `pieria-remux` copies a file's video and one audio track, frame for frame, into HLS
segments that start at chosen video keyframes, as Melete's copy job has ffmpeg do, and matches
ffmpeg's placement and times as observed (`docs/observations/remux-timing.md`): presentation
times on the file's timeline after Matroska's codec delay and MP4's edit list; decode times as
MP4 stores them, or for Matroska worked out from the frames held back; frames placed in
decode-time order, a segment starting at its keyframe. Inputs are Matroska and MP4, the only
files Melete copies from, as their index says where each keyframe is. A copy that starts at a
later segment reads from that keyframe's cluster or sample, and gives the segment the frames a
copy from the start does, with the same times but for counted audio (below). Where ffmpeg's own
restart doesn't (open groups of pictures in Matroska, and the decode times it gives the frames
held back before its first keyframe), Pieria follows ffmpeg's copy from the start. Matroska audio laced into blocks that last no known time (no BlockDuration and no
DefaultDuration), and files whose timestamp scale isn't a whole fraction of a second, are
refused, so the host falls back to ffmpeg. A start that isn't the time of a keyframe the copy meets fails the
copy (status 5), its list not marked ended, as the host waits for every segment its starts name
(`docs/decisions/ts-audio-only.md`).

`pieria remux` writes the segments into a folder as Melete's copy job expects them, with every
packet's times, size and bytes equal to ffmpeg's copy (ffprobe's listing) apart from the
containers' own framing:
- Audio decoded before the copy's first keyframe goes in that keyframe's chunk, as ffmpeg's
  first chunk holds it, rather than in a chunk of its own.
- H.264 into MPEG-TS (`seg{n}.ts`) and HEVC into fMP4 (`init.mp4`, `seg{n}.m4s`) unless
  `--format` says otherwise, as Melete chooses (either codec goes into either format); `pieria-ts`'s and `pieria-fmp4`'s writers make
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

Audio is timed as ffmpeg's copies time it (`docs/observations/ts-audio-only.md`):
- Into MPEG-TS, audio whose frames all hold the same number of samples (AAC, AC-3, MP3) is
  shown at times counted in samples from the first frame read, on a clock whose ticks hold both
  the stored times and the samples, so each is rounded to 90 kHz as ffmpeg rounds it. Its
  stored time still decides its segment (below). Into fMP4 it's counted the same from
  Matroska, and keeps its stored times from MP4, as ffmpeg's fMP4 copies do.
- In fMP4, each track's fragment starts where its last one ended, the last sample of a fragment
  lasting as the file says, as ffmpeg's fragments do.
- Laced Matroska frames are placed through their block's duration, each by where `pieria-mkv`
  says it sits in the lace.
- The program map gives `und` for an MP4 track whose language is `und`.

Decided 2026-12-07 (owner): a copy from a later keyframe counts audio samples from the first
audio frame after that keyframe, as ffmpeg's own copy from there (`-noaccurate_seek -ss`) does,
rather than giving the times a copy from the start gives. Those differ by 8 to 45 ticks of
90 kHz in the audio PES packets measured (AAC at 44.1 and 48 kHz in Matroska, at the 4 s
keyframe), under a frame of audio. Giving the from-start times would mean reading every cluster
from the file's start up to the keyframe, most of a long file for each seek. The same holds in
fMP4: a copy from a later keyframe starts its first fragment at its first sample's own time, as
ffmpeg's restart does, where the copy from the start continues from the fragment before. Its
first samples then come up to a millisecond from the copy from the start's: 1 ms for video at
12 fps, 8 samples of audio at 48 kHz, measured.

Decided 2026-12-07 (owner): video and every frame's segment stay as in the copy from the
start, so segments from a restart meet those of the copy before it with no audio frame repeated
or missing:
- An audio frame's segment is decided by its stored time, which a restart doesn't change. A
  frame stored at or after a keyframe's decode time but counted just before it goes after the
  keyframe. ffmpeg's copy from the start puts such a frame before it, and its restart after it,
  so a session switching between them hears the frame twice. This happened at 7 of Big Buck
  Bunny's 164 keyframes and 3 of Sintel's 217. In a copy from the start, those two chunks
  differ from ffmpeg's, and the chunks after them by their continuity counters.
- Audio stored before the keyframe in its cluster but decoded after the keyframe, as a muxer
  that orders blocks by their times stores it, is kept in the restarted segment, as in the copy
  from the start, at its stored times; counting starts with the first frame after the
  keyframe. ffmpeg's restart skips those frames (two or three of AAC at 44.1 kHz, measured),
  leaving a gap.

Decided 2026-12-11: a copy from an MP4 or AVI file, whose index says where each frame is, is
refused (status 5) once its frames together hold more bytes than the file, or outnumber its
bytes, as only an index pointing frames at the same bytes, or listing empty ones by the million,
makes them do, and copying those would write a small file's data many times over
(`docs/decisions/matroska-copy.md`). The bytes counted are the ones read: AVI's H.264 and HEVC
frames grow when their 3-byte start codes become 4-byte lengths, by a byte a slice, and a
stream of many slices a picture grows past the file's size. A Matroska file stores each block
once, so its frames aren't counted. An edit list moving times further than a 64-bit timestamp
holds is refused too, rather than taken as no move.

Decided 2026-12-25: `--audio-codec flac|alac` beside video in fMP4 decodes the audio and encodes
it without loss, as Melete has ffmpeg do where a player takes FLAC or ALAC but not the source's
codec.
- The encoder, its frames of 4,096 samples, bit depths, fold-down (`--channels`, 2 by default),
  `--levels` and `--compress` are `pieria transcode`'s (`transcode.md`), and so are its threads,
  whatever `--threads` says.
- A frame is placed as a copied one is, by when it's shown against the keyframes' decode times,
  so each segment holds the frames ffmpeg's copy puts there, at the same times.
- Frame k holds the samples from 4,096 × k after the stream's first in every copy. One from a
  later keyframe finds when that keyframe is decoded, leaves out the frames before it, and gives
  the from-start copy's audio byte for byte. ffmpeg's restart starts its frames afresh near the
  keyframe, so its segments don't meet the earlier copy's exactly.
- The samples follow the source's own times, as `transcode`'s do (**Lost audio** in `transcode.md`):
  silence stands where the source's audio is missing, as ffmpeg's FLAC leaves the gap in its
  times, so the sound after it stays in step.
- A later copy starts reading the audio near its keyframe, as `transcode`'s later runs with FLAC
  or ALAC do.
- Video no longer waits for audio once the converted audio has ended, so a short track doesn't
  keep the rest of the video in memory.
- MPEG-TS, and audio Pieria doesn't decode, are refused with status 4 before anything is
  written.

Decided 2026-12-25: `--audio-codec aac` beside video, in fMP4 and in MPEG-TS, decodes the audio and
encodes it to AAC, for players that take the video but not its sound.
- The encoder, its bit rate (`--audio-bitrate`, 192 kbit/s up to two channels and 384 above),
  fold-down, `--levels`, `--compress` and threads are `pieria transcode`'s, as for FLAC and ALAC.
- Frames of 1,024 samples start 1,024 before the stream's first sample, as ffmpeg's do. Where the
  audio has no gaps, each segment held as many as ffmpeg's copy with the same audio settings puts
  there, at the same times, in every file compared, also where the audio ended before the video. A
  gap differs: Pieria fills it with silence, and ffmpeg leaves its frames out. With 1.3 s missing
  from a 4 s segment, Pieria wrote 187 frames and ffmpeg 126.
- A later copy keeps the from-start copy's frame times. It encodes the run-in `transcode`'s later
  runs do (`transcode.md`, **Audio**), after which its bytes are usually the from-start copy's, but
  not always: there 794 of 800 starts in stereo gave the same frames, and 99 of 160 in 5.1.
- fMP4 can't hold a time before zero, so there AAC needs `--offset-ms` of 1,000 or more, as in
  `transcode`. Below that it is refused with status 2, before anything is written. MPEG-TS needs
  none, since it already starts 1.4 s on.
- `--audio-bitrate` with a copy, FLAC or ALAC is refused with status 2.

A segment made by Pieria and one made by ffmpeg don't share an init segment (time scales and a
few header fields differ), so a host should make all of one session's segments with the same
tool.

Decided 2026-12-23: a copy from a later keyframe of an MP4 file reads the audio from its first
sample decoded at or after the keyframe, wherever the file stores it, as copies from AVI do. A
muxer that writes a chunk of each track at a time can put the audio's chunk before the video's,
and reading both from the keyframe's offset lost up to a chunk of audio at the restart.

Why: Melete serves a session's segments from whichever copy made them, so a segment has to be the
same whether the copy started with the file or at a seek. ffmpeg's restart breaks that for open
groups of pictures; Pieria doesn't.

Date: 2026-12-07
