# MP4 into Matroska, as observed

How ffmpeg 9.0.2 copies MP4 streams into Matroska (`ffmpeg -i FILE -map ... -c copy -f
matroska`), and the MP4 atoms that copy reads that no free specification lays out. ffmpeg and
ffprobe were run as black boxes; their source wasn't read. Each finding below was checked on the
MP4, M4A and MOV test files of this repository, and the ones that hold for Pieria's copy are
what `pieria-remux`'s `to_matroska` does (`docs/decisions/matroska-copy.md`).

## The atoms read

- **`mdcv`**, in the sample description of an HEVC file that ffmpeg made from a Matroska file
  with BT.2020 primaries, a D65 white and 1000 to 0.0001 cd/m2: 24 bytes, `33c2 86c4 1d4c 0bb8
  84d0 3e80 3d13 4042 00989680 00000001`. That's 13250, 34500 (green: 0.265, 0.69 in steps of
  0.00002), 7500, 3000 (blue), 34000, 16000 (red), 15635, 16450 (white), then 10,000,000 and 1
  in 0.0001 cd/m2: the order and units of H.265's mastering display SEI message (annex D.2.28).
- **`clli`**: 4 bytes, `03e8 0190`, MaxCLL 1000 and MaxFALL 400 in cd/m2, as H.265's content
  light level SEI message (annex D.2.35).
- **`colr`** of type `nclx`: the three 16-bit code points, then a byte whose top bit ffmpeg sets
  for full range (`nclx 0009 0010 0009 00` for limited BT.2020 PQ). Apple's QuickTime File
  Format documents `nclc`, which has no such byte.
- **The track header's matrix**, written by ffmpeg for `-display_rotation` 90, 180, 270 and -90
  (`a b u c d v x y w`, 1.0 being 0x10000 and `w` 0x40000000): 90 gives `0 -1 0 1 0 0 0 0 w`,
  180 gives `-1 0 0 0 -1 0 0 0 w`, 270 and -90 both give `0 1 0 -1 0 0 0 0 w`. ffmpeg's
  Matroska copy has a Projection with a PoseRoll of 90, 180 and -90 for these, and ffprobe
  shows rotations of 90, -180 and -90.

## How ffmpeg times the copy

- Every block is timed in milliseconds (TimestampScale 1,000,000), at the sample's
  presentation time after the edit list, rounded to the nearest millisecond, as ffprobe gives
  the MP4's packets.
- An audio track whose edit list starts its media later than 0 gets that as its CodecDelay, in
  nanoseconds rounded to the nearest (1008 ticks at 48 kHz: 21,000,000; 481 at 22,050 Hz:
  21,814,059), and its blocks are stored that much later, each the rounded time plus the
  rounded delay: AAC with 1024 ticks of priming at 48 kHz has blocks at 0, 21, 42 ms, which
  ffprobe reads back as -21, 0, 21. Video gets no codec delay: its edit list only moves its
  times. Opus gets its `dOps` pre-skip as the delay, with or without an edit list, and a
  SeekPreRoll of 80 ms.
- AAC without an edit list but with Apple's gapless note gets the note's priming as its delay
  (2112 samples at 24 kHz: 88 ms), as `docs/observations/m4a-gapless.md` describes ffmpeg
  reading the note.
- An edit starting at or after the end of its track's media (96,000 ticks into a single frame of
  50,000) is left aside: the frame keeps its time.
- Where a track's time scale isn't its sample rate, ffmpeg's delay counts the edit's ticks as
  samples: AC-3 at 48 kHz in a 90 kHz track with 480 ticks of priming gets 10 ms, not 5.33, and
  HE-AAC in a 24 kHz track (48 kHz out) with 2112 ticks gets 44 ms, not 88; its copy then shows
  those tracks 4.7 ms and 44 ms later than ffprobe shows the MP4's packets.
- The DefaultDuration of video is its average frame (12 fps stored as 1328 and 1344 ticks of
  16 kHz: 83,333,333 ns); of AAC, a frame of 1024 samples. ffmpeg gives ALAC none.
- An audio frame past the edit list's end is left out (HE-AAC with nine frames of which the
  ninth starts after the edit: eight blocks). In a file with an edit list, the frame the end
  falls in, or a last frame the time table makes shorter than the others, gets a DiscardPadding
  of the rest of a whole frame (AAC's last of 528 ticks: 10,333,333 ns, its block lasting
  11 ms). Past a gapless note's end,
  frames are kept, with padding up to a whole frame.
- A first or last audio frame whose table duration differs from the others gets a
  BlockDuration (Opus's first of 1008 ticks: 21 ms). For AC-3, E-AC-3, DTS and MPEG audio cut by
  the edit list, ffmpeg's last block lasts a whole frame and carries the cut as padding.

## Codec private data

The copy's CodecPrivate is the MP4's record: `avcC` and `hvcC` as they are, AAC's
AudioSpecificConfig from `esds`, Opus's `OpusHead` (`dOps`'s fields after the magic signature and
version 1, little-endian), `fLaC` and `dfLa`'s metadata blocks for FLAC, and the 24 bytes after
`alac`'s version and flags for ALAC. A Dolby Vision `dvvC` becomes a BlockAdditionMapping of
type `dvvC` with the 24-byte record as its extra data.

## What ffmpeg refuses

QuickTime text subtitles (`tx3g`): "Subtitle codec mov_text is not supported". A chapter list's
text track: "Only audio, video, and subtitles are supported". HEVC stored as `dvh1` with
Dolby Vision profile 5: "Tag dvh1 incompatible with output codec id".

## Where Pieria's copy differs

Of the repository's 134 MP4, M4A and MOV test files, Pieria copies 116 and refuses 18 (PCM,
QuickTime text and DVD subtitles, and an index whose samples overlap), and ffmpeg copies 115 of
the 116. Every packet of the 141 streams copied has the source's size and MD5 hash. Of the 140
streams both copy, ffprobe lists 83 the same in both copies, packet for packet, and 53 with the
same times, sizes and hashes but other durations or skip side data on some packets:
- the last packet of AC-3, E-AC-3, DTS and MP2 tracks that an edit list cuts: Pieria gives the
  time table's duration;
- ALAC, for which Pieria writes a DefaultDuration;
- video frames of fragmented files whose durations differ from the others, some of which ffmpeg
  gives a BlockDuration; Pieria gives video none;
- a last Opus frame, or a last AAC frame in a fragmented file, shorter than its table's others:
  Pieria adds DiscardPadding, ffmpeg doesn't. FLAC's, ALAC's and TrueHD's last frame is shorter
  in its own header, so Pieria gives it none.

In 4 streams the times differ:
- the two cases above where ffmpeg's codec delay counts ticks as samples (AC-3 in a 90 kHz track,
  and two HE-AAC files);
- an M4A file with two AAC tracks and Apple's note after both: ffmpeg gives the second track the
  note's priming as its codec delay but leaves its times, so it plays 48 ms later than a
  single track with the same note; Pieria moves it as it moves a single track.

ffmpeg's command line also moves a file whose first packet comes late (a fragment of a longer
file, starting at 10 s) to start at 0; Pieria keeps the file's times.
