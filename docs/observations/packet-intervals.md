# Packets within intervals, as ffprobe lists them, observed

ffprobe 9.0.2 was run with `-select_streams v:0 -show_entries packet=pts_time,dts_time,flags
-read_intervals …` on H.264 with two B-frames between references and a keyframe every half
second, 24 frames a second, in Matroska (with cues and without), MP4, MPEG-TS and AVI, as
`crates/pieria-probe/tests/files/make.sh` makes them (`packets.*`), and on the same encode of
four seconds while working the rules out.

## Where a stretch starts

- `START%…` starts at the keyframe shown at or before `START` in Matroska, MP4 and AVI: 1.95 s
  and 1.999 s gave the keyframe at 1.5 s, 2.0 s the one at 2.0 s, 9 s (past the end) the last
  keyframe, and -5 s the first.
- In an MPEG-TS file it starts near `START`, not at a keyframe: 2.3 s gave a B-frame at
  2.316 s, 1.95 s a frame at 2.108 s, past the end a time beyond the last frame; only a start
  before the first frame gave the first keyframe.
- A stretch with no start (`%…`) starts at the stream's start when it comes first; after
  another stretch it goes on from there, after the packet that ended that stretch, which isn't
  listed: `2.5%+0.3,%+#5` gave the second stretch's packets from 2.792 s, the packet at 2.875 s
  that ended the first stretch left out.

## Where it stops

Before the first packet, in decode order, whose time is at or past the end: its presentation
time, or for AVI, which gives none, its decode time.

- `START%END`: `1.2%1.292` stopped before the packet shown at 1.292 s; `1.0%1.0` listed nothing.
- `START%+SECONDS`: the seconds count from the stretch's first packet, not from `START`:
  `1.2%+0.092` listed only the keyframe at 1.0 s.
- `START%+#N`: N packets.
- `START%`: to the stream's end.

## The times

- **Matroska:** presentation times as stored. Decode times are `N/A` for the first two packets
  after each seek, the stream's reorder count; then each is the presentation time of the
  packet that many places earlier in the order shown: after the keyframe at 1.0 s, its frames
  shown at 1.125, 1.042, 1.083 and 1.167 s got 1.000, 1.042 and 1.083 s from the third on.
- **MP4:** both as stored, through the edit list: the keyframe at 1.0 s decoded at 0.917 s, the
  stream's decode times starting at -0.083 s, two frames early.
- **MPEG-TS:** both from the PES headers, from 1.4 s, where ffmpeg's muxer starts them.
- **AVI:** no presentation time (`N/A`); decode times from the frame count at the stream's rate.
- Every packet of a stream ffmpeg lists as a keyframe is one the container marks: a Matroska
  block's keyframe flag, an MP4 sync sample, an AVI index's keyframe flag; in a transport
  stream, an IDR picture.

## Audio in a transport stream

ffprobe lists a transport stream's audio frame by frame, not PES packet by PES packet: for the
AAC stream of `packets.ts` (`-select_streams a:0`, no intervals) it listed 48 packets, where
the file holds 16 PES packets of that stream, three frames in each.
