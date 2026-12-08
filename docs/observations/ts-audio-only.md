# How ffmpeg writes audio alone into HLS MPEG-TS segments, as observed

`pieria remux` without `--video` copies one audio stream into MPEG-TS segments, as ffmpeg's HLS muxer does when a copy maps audio and no video. H.222.0 leaves the muxer to choose where the clock reference goes and how audio is grouped and timed. ffmpeg also reworks a copy's audio times before muxing. Those choices were learned from ffmpeg's output, as `ts-writing.md` records them for copies with video. FFmpeg's source wasn't read. Every rule below was confirmed against ffmpeg's segments, and the last check compares whole segments byte for byte.

## Files observed

All were made with ffmpeg 9.0.2 as a black box, from generated tone (`sine`) or noise (`anoisesrc`):
- **AAC** from ffmpeg's encoder at 11.025, 22.05, 24, 44.1 and 48 kHz, mono, stereo and 5.1, in Matroska and MP4. Also one copied from Matroska into M4A, so its sample times went through milliseconds.
- **HE-AAC** from Apple's encoder, in MP4 and Matroska.
- **AC-3** and **E-AC-3** at 44.1 and 48 kHz, in Matroska and MP4.
- **MP3** at 22.05, 44.1 and 48 kHz, in Matroska and MP4.
- **Gaps:** files whose times jump by 0.6 ms to 500 ms partway (`asetpts`), at many positions.
- **Laced blocks:** AAC at 44.1 and 48 kHz in Matroska with frames laced 1, 4 and 8 to a block (Xiph lacing), the last 1 to 4 frames in a BlockGroup lasting 13 to 128 ms. ffmpeg's own muxer doesn't lace, so a script written from RFC 9559 put ffmpeg's ADTS frames into Matroska (`crates/pieria-remux/tests/files/laced.py`).

Each went through Melete's copy options for MPEG-TS with the video left out, and `-hls_time` from 0.3 to 10 seconds:

```sh
ffmpeg -copyts -i file:INPUT -map 0:a:0 -sn -dn -max_muxing_queue_size 2048 -c:a copy \
  -avoid_negative_ts disabled -hls_segment_options avoid_negative_ts=disabled -f hls \
  -hls_time 1 -hls_list_size 0 -hls_segment_type mpegts -start_number 0 \
  -hls_segment_filename 'seg%d.ts' ffmpeg.m3u8
```

Scripts outside the repository dumped every transport packet's header, adaptation field and PES header.

## Tables and packets

What differs from a copy with video:

| What | Observed |
|---|---|
| Packet IDs | the audio on 0x100, the first stream's |
| Program map | the clock on the audio's packet ID; the audio's stream type and descriptors as with video, `und` as the language from an MP4 track whose language is `und` |
| Clock reference | in the first transport packet of every audio PES packet, 63,000 ticks (0.7 s) below the packet's time, before zero too. The adaptation field's flags are 0x50: random access and the clock reference. There are no packets for the clock alone. |

The rest is as `ts-writing.md` describes:
- a service description table, the association table and the map, once at the start of each segment;
- continuity counters running on from segment to segment;
- every time 1.4 s on.

Audio is grouped into PES packets as with video: a frame starts a new one when it would take the data past 2,930 bytes, or when it starts 31,500 ticks or more after the packet's first frame. Examples:
- MP3 at 22.05 kHz, 32 kbit/s: 14 frames shared a packet, the last starting 30,563 ticks after the first; the 15th, at 32,914, started a new one.
- AC-3 frames of 768 bytes went three to a packet.
- E-AC-3 frames of 1,536 bytes went one to a packet.

The frames held are written at the segment's end, so no PES packet spans two segments.

## Where segments start

With `-hls_time T`, segment n starts at the first frame at or after the first frame's time plus n·T. For AAC at 48 kHz in MP4, whose first frame is at −1,024 samples (−21.333 ms), the second segment of `-hls_time 4` started at 3.989333 s, the first frame past 3.978667 s. The third started at 7.978667 s, a frame exactly on its start. `pieria remux` takes the starts it's given (`--starts`), so the same segments come from starts at the first frame's time plus whole multiples of T.

## Times

- **Matroska's codec delay** is taken off each block's time rounded to the nearest millisecond. AC-3 at 44.1 kHz has 256 samples of delay, 5.8 ms, so its first frame is at −6 ms; for AAC, 1,024 samples at 44.1 kHz is 23.2 ms, and its first frame is at −23 ms.
- **Counting samples.** For AAC (1,024 samples a frame, 2,048 with SBR), AC-3 (1,536) and MP3 (1,152, or 576 below 32 kHz), ffmpeg doesn't keep the stored times. Matroska stores AAC at 48 kHz at 0, 21, 43, 64 ms; ffmpeg wrote 16, 1,032, 2,056 and 3,080 samples. Its rule, observed:
  - The first frame is expected at 0 samples, so it keeps its stored time unless that's within the reach of the rule below: AAC at 44.1 kHz stored at 1 ms, in Matroska, was written at 0.5 ms (45 ticks), the lowest time that rounds to 1 ms, with video or without, and whatever the video's first decode time. Stored at 0 or 2 ms, or at 44 samples in MP4, it kept its time.
  - Each later frame is expected where the one before ends, in samples.
  - The samples that round to the stored time are those within half a stored tick of it, each bound rounded outwards to a whole sample: ±24 at 48 kHz in milliseconds. A frame expected among them is written there.
  - A frame expected outside them, but within one such interval's width of a bound, is moved to that bound. Frame 2 above was expected at 1,040, 8 past the bound at 1,032, and was written at 1,032.
  - A frame expected further off takes its stored time, and counting starts again from it.
- **Where the line falls.** In units of the interval's width (1 ms here):
  - expected up to 1.54 widths from the stored time: always moved to the bound (at 11.025, 22.05, 24, 44.1 and 48 kHz);
  - from 1.60 widths: always its stored time.
  - The rule's line, one width past a bound, sits 1.5 widths from the stored time, plus a sample or two where the bounds and the width are rounded to whole samples.
- **MP4 counting in samples.** A track that counts in samples itself is counted the same way, so a frame moves by a sample at most: in the M4A copied from Matroska, 2 ticks of 90 kHz.
- **E-AC-3** frames hold 256 to 1,536 samples, and ffmpeg keeps their stored times: at 44.1 kHz in Matroska, every frame was written at its stored millisecond.
- **Laced Matroska blocks.** A block lasts B ticks: its BlockDuration, or without one its n frames' DefaultDuration added up and rounded down. Its k-th frame is stored at the block's time plus floor(k·B/n), and lasts up to the next one's place, the last up to B. Eight AAC frames at 48 kHz without a BlockDuration last 170 ms and come at 0, 21, 42, 63, 85, 106, 127 and 148 ms. Four frames in a BlockGroup lasting 86 ms come at 0, 21, 43 and 64 ms. ffprobe lists these times and durations, and samples are counted from them as from any other.
- **The 90 kHz clock.** Counted samples are rescaled to the 90 kHz clock to the nearest tick. A stored time taken as it is (the first frame's, or after a gap) is rescaled from the stored clock directly: −23 ms is −2,070 ticks, not the −2,069 that −1,014 samples would give.

## The list

ffmpeg's `ffmpeg.m3u8` gives each segment's length, six decimals of seconds, from the 90 kHz times written:
- **Every segment but the last** runs from its first frame to the next segment's.
- **The last** gets the durations of its frames added up:
  - **Its first frame** counts as the stream's first frame lasts, as ffmpeg's reading of the file gives it: as stored, which for AAC at 48 kHz in Matroska is 21 ms, the codec's frame rounded down, and in MP4 1,024 ticks; an M4A whose first sample lasts 1,036 samples gave 1,036. MPEG audio counts as MP3's frame instead (576 samples below 32 kHz), even for MP2, which ffmpeg names MP3 in MP4 and in Matroska copied from it. The exception is an MP4 track whose samples all last the same in its table: there MPEG audio's first frame counts as stored too. ffprobe lists the first packet's duration the same way: for MP2 in MP4 at 16, 22.05 and 24 kHz, 1,152 samples where the table holds one duration, 576 where the last sample is shorter, whichever the rate.
  - **Every other frame** counts the duration ffmpeg's reading of the file gives it, as ffprobe lists it. That's the file's own, a Matroska block's part or an MP4 sample's, except for MP3 in either container and AC-3 and E-AC-3 in MP4, whose durations come from their frames' samples even where the file stores the last frame shorter.
  - **Examples.** A last segment of 95 AAC frames from Matroska, the last block lasting 11 ms, was listed as 1.985 s: 94 × 21 ms + 11 ms. One of 5 frames whose last 4 were laced in a block of 128 ms was listed as 0.149 s: 21 ms + 4 × 32 ms. A last segment of a single frame stored as lasting 512 samples was listed as 0.021333 s, the codec's 1,024 samples.

## What wasn't covered

- Several audio streams without video. `pieria-ts`'s writer refuses them.
- Opus, which the writer doesn't write yet.
- A copy that restarts with `-ss`: Melete has no audio-only copy to restart. Pieria's copy from a later segment gives the frames a copy from the start gives that segment.
- MP2 or MP1 named MP3: the frames after a segment's first count as their header's layer says (1,152 samples for MP2). Every segment and list matched in 184 runs (`-hls_time` 1 and 0.5) of MP2 at 16, 22.05, 24, 32, 44.1 and 48 kHz and MP3 at the same but 44.1 kHz, 2 to 3.1 s long, in MP4 and in Matroska copied from it; before MP4's table of one duration was looked at, the lists of 10 of the 46 MP4 files differed. MP1, which ffmpeg doesn't encode, wasn't observed.
- E-AC-3 samples in MP4 holding several syncframes: ffmpeg's encoder writes 6-block frames only. Pieria adds up the blocks of independent substream 0's syncframes in a sample, as ETSI TS 102 366 defines them, for the list's lengths.
- Starts that no frame is shown from before the next start: Pieria refuses them (`docs/decisions/ts-audio-only.md`), where ffmpeg's `-hls_time` never makes one.

## The same in copies with video

ffmpeg's MPEG-TS copies with video, made with Melete's copy options (a chunk per keyframe), time audio the same way:
- **Counting samples.** An H.264 file with AAC at 48 kHz in Matroska had its audio PES packets written up to 45 ticks away from the stored milliseconds. The rule above gives ffmpeg's times, from the file's first audio frame, for AAC at 11.025 to 48 kHz, AC-3 and MP3 in Matroska, and for AAC in MP4 files copied from Matroska, whose times jitter by a millisecond.
- **Laced blocks** are placed through their block's duration, as above. E-AC-3, whose stored times ffmpeg keeps, shows the placement alone: laced four frames to a block at 44.1 kHz, its frames came 0, 34, 69 and 104 ms into each block of 139 ms, not 34 ms apart.
- **A copy from a later keyframe** (Melete's `-noaccurate_seek -ss` just past the keyframe, audio decoded before its decode time dropped) counts from the first audio frame after the keyframe in the file, which keeps its stored time. Its audio PES times differ from ffmpeg's copy from the start by 8 to 45 ticks: at the 4 s keyframe, AAC at 44.1 kHz gave −18, −12 and −8 ticks for the chunk's three PES packets, AAC at 48 kHz −45, −30 and −30.
- **Seams.** ffmpeg's copy from the start places audio among the chunks by its counted time, and its restart places the first frame after the keyframe by its stored time. A frame stored at the keyframe's decode time but counted before it is then in both: in a file of H.264 without B-frames and AAC at 44.1 kHz starting 72.45 ms in (`h264-seam.mkv`), the frame stored at 2,000 ms ended chunk 1 of the copy from the start and began the copy from the 2 s keyframe.
- **Audio stored before the keyframe.** Where the AAC frames shown before a keyframe but decoded after it (929, 952 and 975 ms before a keyframe shown at 1,000 ms and decoded at 917 ms) are stored before it in its cluster, ffmpeg's restart from that keyframe began with the first frame stored after it: at 975 ms with two such frames, at 998 ms with three. The copy from the start had them in the keyframe's chunk.
- **The program map** gives `und` as the language of an MP4 track whose language is `und`, as without video.

ffmpeg's fMP4 copies, with Melete's options (`frag_discont`, no `sidx`), time a fragment per keyframe this way:
- **From Matroska**, audio is counted in samples, as into MPEG-TS. In a file of HEVC with AAC at 44.1 kHz, 7 of 346 audio samples differed from the counted times, each the first of a fragment.
- **Fragment starts.** Each track's fragment starts where its last one ended, and the last sample of a fragment lasts as the file says: its block's duration in whole milliseconds, moved to the track's ticks on its own. That's 23 ms, 1,014 samples, for AAC at 44.1 kHz, and 83 ms for video at 12 fps. The first sample of the next fragment lasts up to the second's time, so only it moves, by up to a millisecond, and a video frame keeps its composition offset: at 12 fps the keyframe stored at 2,000 ms was shown at 1,999 ms, its decode time 1,416 ms rather than 1,417.
- **From MP4**, the stored times are kept, even where they jitter by a sample and its MPEG-TS copies count them; a sample's stored duration always reaches the next sample, so fragments start at their stored times.
- **A copy from a later keyframe** starts its first fragment at that sample's own time: in the 12 fps file's copy from 2 s, its first audio sample came 8 samples (at 48 kHz) before the copy from the start's.

Pieria's fMP4 copies do the same. Every sample's times, duration and size matched ffmpeg's in 17 copies: HEVC with AAC, AC-3 and E-AC-3, laced or not, at 12, 24 and 30 fps without and with B-frames and with open groups of pictures, from Matroska and MP4, and Big Buck Bunny's HEVC from MP4. The three at 12 and 30 fps with B-frames need the first frames' decode times stepped as `remux-timing.md` describes. Big Buck Bunny's HEVC from Matroska matched but at its seams (`docs/decisions/remux.md`). Before, none of the 13 copies from Matroska matched.

**The check.** Pieria's segments were set beside ffmpeg's chunks, byte for byte without the service description table, in 84 files: the codecs and rates above in Matroska and MP4, laced AAC, AC-3 and E-AC-3, the files `ts-writing.md` observed, Big Buck Bunny, and Sintel from both containers. Of 884 chunks, 518 were equal and 853 equal but for continuity counters. Pieria decides segments by stored times (`docs/decisions/remux.md`), so at the seams above it moves the frame to the later chunk where ffmpeg's copy from the start has it in the earlier: at 7 of Big Buck Bunny's 164 keyframes and 3 of Sintel's 217, each changing two chunks and the counters of every chunk after. Copies from the 2nd, 4th, 5th and 7th keyframe of 10 files equal ffmpeg's own restarts in 188 of 192 chunks. The rest differ for reasons other than the audio's times:
- **Audio before the first video frame**, in 7 files, Big Buck Bunny among them: audio decoded before the first keyframe (AAC at 11.025 kHz, whose first frame is at −93 ms against the video's −83 ms; files without B-frames, whose video is decoded from 0). ffmpeg's first chunk holds it, written after the keyframe, as audio is held for grouping; Pieria wrote it before, in a chunk of its own, which also moved every later chunk's continuity counters. Pieria now puts it in the first keyframe's chunk too: all 7 files then match, Big Buck Bunny up to its first seam (chunk 18), and an HEVC copy into fMP4 from MP4 gets one first fragment, as ffmpeg's does.
- **Matroska video's decode times for frames held back**, in the 4 restarts that differ, all chunk 0 of a copy of H.264 at 30 fps with MP3 at 22.05 kHz from its 2nd, 4th, 5th and 7th keyframe. From the 4th, at 2.4 s, the second frame's decode time was 2,366 ms in ffmpeg's restart and 2,367 ms in Pieria's, which is what both copies from the start give it. A frame lasts 33.33 ms. ffmpeg gives the frames held back before its first keyframe, whether at the start of the file or of a restart, the smallest time less R frames rounded to the millisecond (2,333 ms, −67 ms from the start), and each one after it a whole frame of milliseconds rounded down (33 ms) later. That rule fit every rate measured, in Matroska files of H.264 with B-frames: 12, 15, 23.976, 24, 25, 29.97, 30, 50, 59.94 and 60 fps, and every chunk of copies from the start of those files, and of four of them copied into MP4, matched. Pieria follows it at the start of the file; a restart keeps the times of the copy from the start (`docs/decisions/remux.md`).

## The check

**76 runs over 53 files.** Every segment equals ffmpeg's byte for byte once its service description table's packets are taken out: 1,089 segments, 564,571 transport packets, 41,400 PES packets. Every length in the list equals ffmpeg's. The runs, with `-hls_time` from 0.3 s to 10 s:
- the codecs and containers above;
- the gap files;
- 20 laced files, each cut at 0.3 s and 0.5 s;
- AAC and MP3 lasting 3 minutes, in 31 segments each;
- the benchmark's files (`docs/benchmarks/2026-12-07-remux-audio.md`), 4 minutes to an hour, in 6 s segments: 763 segments.

`crates/pieria-cli/tests/remux_audio.rs` repeats the check on six files that `crates/pieria-remux/tests/files/make.sh` makes:
- AAC in Matroska with a gap, and in MP4;
- AC-3 and MP3 in Matroska;
- E-AC-3 in MP4;
- AAC laced four frames to a block, the last block lasting 128 ms.
