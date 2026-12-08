# AAC's program configurations, as observed

A stream whose channel configuration is 0 lists its channels in a program configuration: in its
AudioSpecificConfig, where `aac-setup-data.md` observed its layout in encoders' configs, or in a
frame, as element type 5. This file records what ffmpeg 9.0.2's decoder (`-c:a aac`), run as a
black box, makes of one: the speakers it gives the channels, how a frame's elements find their
place, and what a program in a frame does to the frames after it. No ISO text, transcription or
decoder source was read. `crates/pieria-aac/src/tables/program_measure.py` builds the streams
and prints what ffmpeg gave. `docs/decisions/aac-program-config.md` says what Pieria follows.

## Where encoders put it

ffmpeg's encoder writes configuration 0 for 2.1, quad, hexagonal, 6.1 (back), 7.1 (wide) and
octagonal. In MP4 and Matroska the program sits in the config. In ADTS it's the first element of
the stream's first frame, and of no other frame. AudioToolbox, through ffmpeg, writes one for
quad, 6.0, hexagonal, 7.0 and octagonal, into the config.

## In a frame

The element's layout is the config's (`aac-setup-data.md`), after its 3-bit type, with its
padding counted from the frame's first bit. ffmpeg's ADTS files read so, and so did crafted
frames whose later elements decoded only when the program ended where that layout says. Fields
the encoders never set were checked the same way, each set in turn on a 5.1 program with
elements after it. Every one decoded the same channels to the same speakers:

- a mono and a stereo mixdown, each a flag and 4 bits;
- a matrix mixdown, a flag and 3 bits;
- 7 associated data elements, 4 bits each;
- 3 coupling channel elements, 5 bits each;
- a 200-byte comment.

ffmpeg reads past the profile and rate fields: programs with profile 0, 2 or 3, and with rate
indexes 4, 12 or 15 in a 48000 Hz stream, decoded the same, in a frame and in a config. In a
frame, a rate that differs from the stream's draws a warning and nothing else. In a Matroska
config, a stereo program with rate 4 or 15, or profile 0 or 3, decoded its frames in stereo.

A program without channels gives ffmpeg nothing to decode by. In a config, ffmpeg decoded no
frame and ffprobe gave the container's channel count; as the first frame's program, nothing
decoded either.

## The speakers

Each program of up to three front, three side and three back elements, with no low-frequency
channel or one, and each of up to three front, two side and three back elements, with two or
three, was decoded with every channel marked by its own line (9,899 programs). ffmpeg gave 659
of them the speakers of the rule below, every program the rule lays out. Of the 9,240 it
doesn't, 2,440 lost channels: ffmpeg decoded fewer than the program lists, as few as the front
pair. The other 6,800 kept their channels. Those looked at by hand had ffmpeg's default layout
for the channel count with the channels in the program's order (2.1 for three, 4.0 for four,
5.1.4 for ten and so on), or an unnamed order; the rest weren't looked at one by one.

The rule, by group in the program's order:

- **Front:** with an odd channel count, the first element is a single and is the front centre;
  otherwise there's no centre. The rest split into pairs, each a channel pair or two singles in
  a row. One pair is the front left and right. Two are the front left and right of centre, then
  the front left and right.
- **Side:** no pair, or one, the side left and right.
- **Back:** with an odd channel count, the last element is a single and is the back centre,
  after the pairs. One pair is the back left and right. Two are the side left and right, then
  the back left and right, when the side has none.
- **Low-frequency:** one is the LFE, two the LFE and LFE2.

The rule doesn't lay out a single that isn't first in front or last at the back, a single left
without a partner, three front pairs, two side pairs, two back pairs after a side pair, or three
low-frequency channels. Two programs that name the same element twice decoded without an error,
and weren't looked at further.

Every program the encoders above wrote follows the rule. AudioToolbox's own decoder took some
of them differently, and refused others: a front pair with an LFE, or with a side pair, decoded
nothing. Only ffmpeg's decoder was followed here.

## Frames' elements

With a 5.1 program listing a front single and pair, a back pair and an LFE, ffmpeg's
`-channel_order coded` gives the channels in the program's order whatever order the frame codes
its elements in:

- elements reversed, or the two pairs' tags swapped, land by kind and tag;
- an element the program doesn't name (a single with tag 5) makes the frame an error;
- a frame without the back pair decodes, with that pair's output not silent but holding other
  channels' audio.

A frame with two programs takes the first and warns about the second. Whether the frame then
decodes turned on the first program's channel count, and on nothing else seen: with a stereo
program second, and the first frame's elements after both, 13 programs went

| First program's channels | Frame |
|---|---|
| 2, 3, 4, 6 (two), 7, 8 (three) | an error |
| 9 (two), 10, 11 | decoded, the second program read past |

A second program of three front pairs, which the rule doesn't lay out, went the same way: an
error after 5.1, read past after ten channels. A second program in the first frame of ffmpeg's
hexagonal made that frame an error. A program after a frame's channels came too
late for them: with no program before, every frame was an error.

## Programs from frame to frame

ffprobe's channels for each frame:

| Stream | Channels by frame |
|---|---|
| ADTS, configuration 0: a stereo program, then a 3.0 one in frame 2 | 2, 2, 3, 3 |
| ADTS, configuration 0: the stereo program, then 3.0's elements without a program | 2, 2, then errors |
| ADTS, configuration 0, no program | nothing decoded |
| ADTS, configuration 2: a 3.0 program in frame 2 only | 2, 2, 3, then errors |
| ADTS, configuration 2: the 3.0 program in frames 2 and 3 | 2, 2, 3, 3 |

So a program in a frame lays out that frame and the frames after it, until another comes. An
ADTS header with a channel configuration lays each frame out by that configuration again. In
Matroska, where frames have no header, a program in a frame of a configuration 2 stream lasted
for the rest of it.

## Damaged frames

ffmpeg's hexagonal stream with frame 5's payload replaced by an empty program and zeros: ffmpeg
called the frame an error and decoded the other 11 in six channels. With frame 5 a stereo
program and nothing after it instead: ffmpeg decoded 11 frames, five in six channels and six in
two. A damaged frame's program changed the layout of the rest of the stream.

## SBR with a program

AudioToolbox's stereo HE-AAC frames (a 24000 Hz core) behind a Matroska config of configuration
0 with a stereo program, in AAC LC's form and in HE-AAC's explicit one (object type 5), and in
ADTS with configuration 2 and a stereo program in frame 3, or configuration 0 and one in every
frame: ffprobe gave each HE-AAC, 48000 Hz, two channels, as for the frames under configuration
2, and ffmpeg decoded all 11 frames.

`he_program_measure.py` compared ffmpeg's samples, frame by frame, with its decode of the same
files without a program: AudioToolbox's stereo file, its mono file (a 22050 Hz core) and its
HE-AACv2 file (a mono core with parametric stereo), the last two behind a program of one single
channel. Each gave the same samples, two channels a frame, with the program:

- in a Matroska config of configuration 0, in AAC LC's form and in object type 5's;
- in every ADTS frame, and in the first alone, under configuration 0;
- in the first frame, then one naming tag 1 from frame 3, whose elements took tag 1.

A program in frame 3 of the ADTS stream with its channel configuration gave the same samples
for the stereo file. For the two mono files it didn't. In the mono file the right channel alone
differed, by up to 0.6, in the two frames ffmpeg gave after it. In the HE-AACv2 file the
samples differed by up to 0.6 in those two frames, and the difference fell to 6e-9 over the
next five. With the program in frame 0 alone, the mono file's samples differed by up to 1e-5
in frames 1 and 2, and the HE-AACv2 file's by up to 0.1 in frames 2 and 3. The same frames as
Matroska's raw frames under configuration 1, with the program in frame 0 or frame 3, gave
the same samples as without it: the difference comes with ADTS, whose next header lays the
frames out by the configuration again.

With a silent single before the stereo file's pair, under a program listing both, ffmpeg gave
three channels a frame. With the stereo file's frames under a stereo program, then the mono
file's under a program of one single from frame 3, it gave two channels throughout.

## What a decoder keeps when the layout changes

The transform's overlap carries a frame's second half into the next. Crafted streams changed
the program between frames, with the same layout name so that ffmpeg's output stayed one
stream, and showed where each overlap went:

- front single and pair (S0 C0), then three singles (S0 S1 S2): the single kept its overlap;
  S1 and S2 started from silence;
- two singles, then the same with their tags swapped: each output channel kept the overlap it
  had, so S1, now first, took S0's;
- a front pair and a back single (C0, back S0), then three singles: S0, now first in front,
  took the back single's overlap; the others started from silence;
- a pair and an LFE, then the pair and a back single: the single started from silence;
- two singles, then one (S1): it took the first single's overlap.

That is, the n-th element of each kind takes the overlap of the n-th element of that kind
before. `program-change.aac` showed the overlap is kept while a layout lacks the element: after
3.0 as S0 C0, then three singles, a 3.0 of S1 and C3 gave C3 the overlap C0 left two layouts
earlier.

## The test streams

`program_measure.py` writes three streams, each frame's channels eight bands of random values:

- `program-order.aac`: ten channels (front single and pair, a side pair of two singles, a back
  pair and single, two LFEs), each frame's elements in a new order, and a second program in the
  first frame;
- `program-change.aac`: 3.0 as S0 C0, then S0 S1 S2, then S1 C3, then C0 S0 again, four frames
  each;
- `program-reset.aac`: configuration 2, with a program naming pair 1 in frame 3.

## What program_measure.py printed

    programs swept: 9899; {"matched": 659, "refused, ffmpeg drops channels": 2440,
      "refused, ffmpeg lays them out otherwise": 6800}
    A later program in a frame
      SC            C   1  then three front pairs: frame 0 an error
      SC        SS  CS  2  then three front pairs: read past
      C                 0   2 channels: frame 0 an error
      SC                0   3 channels: frame 0 an error
      C             C   0   4 channels: frame 0 an error
      SC            C   1   6 channels: frame 0 an error
      SC            CS  0   6 channels: frame 0 an error
      SCC           C   0   7 channels: frame 0 an error
      SC            CS  2   8 channels: frame 0 an error
      SSSSSSSS          0   8 channels: frame 0 an error
      SC        SS  CS  0   8 channels: frame 0 an error
      SCC       SS  C   0   9 channels: read past
      SC        SS  CS  1   9 channels: read past
      SC        SS  CS  2  10 channels: read past
      SCC       SS  CS  1  11 channels: read past
    Damaged frames
      frame 5 an empty program               11 frames decoded, channels [6, 6, 6, 6, 6, 6, 6, 6, 6, 6, 6]
      frame 5 a stereo program, no elements  11 frames decoded, channels [6, 6, 6, 6, 6, 2, 2, 2, 2, 2, 2]
      frame 0 with a second program       11 frames decoded
    Programs in configs
      an empty program, a pair's frames: ('LC,48000,2', [])
      a stereo program with {'rate': 4}  ('LC,48000,2', [2, 2, 2])
      a stereo program with {'rate': 15} ('LC,48000,2', [2, 2, 2])
      a stereo program with {'profile': 0} ('LC,48000,2', [2, 2, 2])
      a stereo program with {'profile': 3} ('LC,48000,2', [2, 2, 2])
      HE-AAC, configuration 2                    HE-AAC,48000,2, 11 frames
      HE-AAC, configuration 0, a stereo program  HE-AAC,48000,2, 11 frames
      HE-AAC, object type 5, a stereo program    HE-AAC,48000,2, 11 frames
      HE-AAC, ADTS 2, a program in frame 3       HE-AAC,48000,2, 11 frames
      HE-AAC, ADTS 0, a program in each frame    HE-AAC,48000,2, 11 frames
    Test streams
      program-order: 12 frames, 10 channels
      program-change: 16 frames, 3 channels
      program-reset: 8 frames, 2 channels
