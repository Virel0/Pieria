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
indexes 4, 12 or 15 in a 48000 Hz stream, decoded the same, in a frame and in a config.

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

A frame with two programs takes the first and reads past the second, with a warning. A program
after a frame's channels came too late for them: with no program before, every frame was an
error.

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
    Test streams
      program-order: 12 frames, 10 channels
      program-change: 16 frames, 3 channels
      program-reset: 8 frames, 2 channels
