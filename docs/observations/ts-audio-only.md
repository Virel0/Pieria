# How ffmpeg writes audio alone into HLS MPEG-TS segments, as observed

`pieria remux` without `--video` copies one audio stream into MPEG-TS segments, as ffmpeg's HLS muxer does when a copy maps audio and no video. H.222.0 leaves the muxer to choose where the clock reference goes and how audio is grouped and timed. ffmpeg also reworks a copy's audio times before muxing. Those choices were learned from ffmpeg's output, as `ts-writing.md` records them for copies with video. FFmpeg's source wasn't read. Every rule below was confirmed against ffmpeg's segments, and the last check compares whole segments byte for byte.

## Files observed

All were made with ffmpeg 9.0.2 as a black box, from generated tone (`sine`) or noise (`anoisesrc`):
- **AAC** from ffmpeg's encoder at 11.025, 22.05, 24, 44.1 and 48 kHz, mono, stereo and 5.1, in Matroska and MP4. Also one copied from Matroska into M4A, so its sample times went through milliseconds.
- **HE-AAC** from Apple's encoder, in MP4 and Matroska.
- **AC-3** and **E-AC-3** at 44.1 and 48 kHz, in Matroska and MP4.
- **MP3** at 22.05, 44.1 and 48 kHz, in Matroska and MP4.
- **Gaps:** files whose times jump by 0.6 ms to 500 ms partway (`asetpts`), at many positions.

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
  - The first frame keeps its stored time.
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
- **The 90 kHz clock.** Counted samples are rescaled to the 90 kHz clock to the nearest tick. A stored time taken as it is (the first frame's, or after a gap) is rescaled from the stored clock directly: −23 ms is −2,070 ticks, not the −2,069 that −1,014 samples would give.

## The list

ffmpeg's `ffmpeg.m3u8` gives each segment's length, six decimals of seconds, from the 90 kHz times written:
- **Every segment but the last** runs from its first frame to the next segment's.
- **The last** gets the durations of its frames added up, as ffmpeg's reading of the file gives them. A last segment of 95 AAC frames from Matroska, the last block stored as lasting 11 ms, was listed as 1.985 s: 94 × 21 ms + 11 ms. Those durations are the file's own, a Matroska block's or an MP4 sample's, except for:
  - MP3 in either container;
  - AC-3 and E-AC-3 in MP4,

  whose durations come from their frames' samples, even where the file stores the last frame shorter. ffprobe lists the same durations.
- **A last segment of a single frame** gets the duration of the frame before it instead: 0.021333 s for a last AAC frame stored as lasting 512 samples. Last segments of 2, 3, 4 and 6 frames each got their own frames' durations.

## What wasn't covered

- Several audio streams without video. `pieria-ts`'s writer refuses them.
- Opus, which the writer doesn't write yet.
- A copy that restarts with `-ss`: Melete has no audio-only copy to restart. Pieria's copy from a later segment gives the frames a copy from the start gives that segment.
- MP3 in MP4 isn't copied. The probe doesn't name its object types (0x69, 0x6B) as MP3, so the copy refuses the stream, with video or without.

## The same in copies with video

ffmpeg counts audio samples in its copies with video too. An H.264 file with AAC at 48 kHz in Matroska had its audio PES packets written up to 45 ticks away from the stored milliseconds that Pieria's copy with video writes. That copy doesn't count samples yet. The rounding of Matroska's codec delay applies to both copies: before it, AC-3 at 44.1 kHz started at −5 ms in Pieria's copies, against ffmpeg's −6 ms.

## The check

**36 runs over 33 files.** Every segment equals ffmpeg's byte for byte once its service description table's packets are taken out: 949 segments, 563,205 transport packets, 41,220 PES packets. Every length in the list equals ffmpeg's. The runs, with `-hls_time` from 0.3 s to 10 s:
- the codecs and containers above;
- the gap files;
- AAC and MP3 lasting 3 minutes, in 31 segments each;
- the benchmark's files (`docs/benchmarks/2026-12-07-remux-audio.md`), 4 minutes to an hour, in 6 s segments: 763 segments.

`crates/pieria-cli/tests/remux_audio.rs` repeats the check on five files that `crates/pieria-remux/tests/files/make.sh` makes:
- AAC in Matroska with a gap, and in MP4;
- AC-3 and MP3 in Matroska;
- E-AC-3 in MP4.
