Decision: `pieria remux` copies one audio stream with no video into MPEG-TS segments, as ffmpeg's
HLS muxer does with Melete's copy options and no video mapped. The rules come from observing
ffmpeg's output (`docs/observations/ts-audio-only.md`); `pieria-ts`'s writer
(`docs/decisions/ts-writer.md`) makes the bytes.
- The audio goes on packet ID 0x100 and carries the program clock. A clock reference starts
  every PES packet, 0.7 seconds behind its time, before zero too.
- Each segment is one transport stream: the tables, then the audio grouped as with video, the
  frames held written out at its end.
- A segment starts at the first frame shown at or after its start time. Segments no frame falls
  in aren't written.
- For codecs whose frames hold a fixed number of samples, AAC, AC-3 and MP3, frames are timed by
  counting samples from the stored times, as ffmpeg does. Matroska's codec delay is rounded to
  the nearest tick, in copies with video too.
- The list gives each segment's length as ffmpeg's list does.
- Inputs are Matroska and MP4; the codecs are those the writer carries, AAC, AC-3, E-AC-3 and
  MP3. fMP4 output isn't offered.
- The writer refuses several audio streams without video, which weren't observed.
- A copy from a later segment reads the file from its start and drops the frames before that
  segment's, so its segments hold the same frames, with the same times, as a copy from the start.

Every segment equals ffmpeg's byte for byte, without the service description table that
`ts-writer.md` leaves out. That held in 949 segments from 36 runs, and every length in the list
matched.

Why: The owner listed audio-only MPEG-TS writing as a stage-2 gap to close before stage 3.
Melete itself has no audio-only MPEG-TS output today: at its commit d5acd0d, every HLS plan
needs a video stream (`Plan::video` in `src/transcode/plan.rs`, line 14, and `plan()`'s "the
file has no video stream", line 137), and music goes through `src/music_convert.rs`, which
converts whole files to M4A, FLAC, Ogg or MP3 and serves them with byte ranges. The command is
built so that an audio-only HLS stream, if Melete adds one, can come from Pieria rather than
ffmpeg without changing what players receive. Matching ffmpeg exactly makes the check a
comparison of bytes rather than a judgement, as for copies with video. Reading from the start
for a later segment costs little for audio, and needs no index of audio frames.

Date: 2026-12-07
