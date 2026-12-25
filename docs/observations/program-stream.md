# DVD's private streams and ffprobe's reading of program streams, as observed

ITU-T H.222.0 leaves private streams 1 and 2 to whoever uses them. DVD's use of them is in a
specification that isn't free. It was learned from files ffmpeg 9.0.2 wrote (`-f vob`, `-f dvd`,
`-f svcd`) from generated picture and tone, from ffprobe 9.0.2's answers for those files and for
copies with single bytes changed, and from openly published descriptions: dvd.sourceforge.net's
DVD-Video pages (a private stream's first byte is its number; private stream 2 carries
navigation) and forum posts at doom9.org giving AC-3 from 0x80, DTS from 0x88 and LPCM from 0xA0.
No other program's source was read.

## Private stream 1 (PES stream ID 0xBD)

The data's first byte numbers the stream. One file's packets were renumbered and ffprobe asked
what it saw:

| Number | ffprobe lists |
|---|---|
| 0x20 to 0x3F | `dvd_subtitle` |
| 0x80 to 0x87 | `ac3` |
| 0x88 to 0x8F, 0x98 to 0x9F | `dts` |
| 0xA0 to 0xAF | `pcm_dvd`, or `mlp` where LPCM's header doesn't fit |
| 0xB0 to 0xBF | `truehd` |
| 0xC0 to 0xCF | `ac3` |
| 0x49, 0x69 | `ivtv_vbi` |
| the rest of 0x00 to 0x1F, 0x40 to 0x7F, 0x90 to 0x97 and 0xD0 to 0xFF | nothing |

Every number of the last two rows was tried, with DVD's audio header after it. Of the others,
0x20, 0x21, 0x3F, 0x87, 0x88, 0x8F, 0x98, 0x9F, 0xA0, 0xA7, 0xA8, 0xAF, 0xB0, 0xB8, 0xC0, 0xC7 and
0xCF were; 0x80, 0x88, 0xA0 and 0xA1 are among those ffmpeg wrote. The rest of each range is taken
to go with its ends.

Data that starts straight with an AC-3 or E-AC-3 frame, without a number or header, is listed as
0x80, `ac3` or `eac3` as its frames are. So was data that starts with the sync word 0B 77 and no
frame's header. Where such a stream's packets started within frames, ffprobe took the byte each
started with for a number, and listed up to six streams more.

For audio, three bytes follow the number: how many frames start in the packet, and a 16-bit
pointer to the first of them, counted from 1 at the byte after the pointer; both are 0 where none
starts. The pointer led to a sync word in all 298 packets that had one, in three files of AC-3, DTS
and both.

Subpictures have the number alone, and a unit that takes several packets has its time on the
first.

## LPCM's header

LPCM has three more bytes before its samples, which the pointer counts over (it is 4 in every
packet). The first (0x0C from ffmpeg) and third (0x80) aren't read. The second is the format:

| Bits | Meaning | Confirmed by |
|---|---|---|
| 2 | depth: 0 16 bits, 1 20, 2 24; 3 isn't read by ffprobe | 0 and 2 asked of ffmpeg, all by ffprobe |
| 2 | rate: 0 48,000 Hz, 1 96,000, 2 44,100, 3 32,000 | 0 and 1 asked of ffmpeg, all by ffprobe |
| 1 | no effect seen | |
| 3 | channels less one | 1, 2 and 6 asked of ffmpeg, all by ffprobe |

ffprobe names the layouts mono, stereo, 2.1, 4.0, 5.0, 5.1, 6.1 and 7.1 for 1 to 8 channels, and
gives the bit rate as rate times channels times depth.

The samples follow big-endian, the channels interleaved in the order of ffprobe's layout: 5.1
given to ffmpeg came back from its packets in the same order. Which byte each decoded sample came
from was read off ffmpeg's decoding of packets filled with their own offsets, for every depth and
channel count:

- 16 bits: one sample after another.
- 24 bits: groups of four samples, whatever the channels, or of two in mono: the high 16 bits of
  each, then the low 8 bits of each.
- 20 bits: the same groups, the low 4 bits of two samples to a byte, the first in the high half.
- A packet can end within a group or a frame, and the next packet goes on from there: 5.1 at 24
  bits came in packets of 1,998 bytes, 111 frames but 166 groups and a half, though each packet's
  pointer still gave 4. So the pointer doesn't say where a group starts, and neither does any other
  byte before the samples: all seven were the same in every packet of a stream, in each of 11
  files.

At the end of a stream cut within a group, ffmpeg gave up to two frames fewer than the bytes hold.

## Private stream 2 (0xBF)

ffprobe lists a stream, `dvd_nav_packet` with ID 0x1BF, for packets of 980 bytes starting with 0
and of 1,018 starting with 1, which ffmpeg's DVD muxer writes at each group of pictures. It
listed nothing for 980 starting with 1 or 7, 1,018 starting with 0 or 7, or lengths 979, 1,017
and 2,028.

## Which streams ffprobe lists

In the order their first packets come. In a file of 31 MB with a subtitle stream starting further
in each time, ffprobe listed it at 4.66 MB and not at 5.16 MB, nor at 5.7, 6.2 or 7.2 MB; it did at
21.7 MB of 31, with its own later packets near the end of the file, read for the duration. A
PES stream ID of 0xF0, 0xFA or 0xFD holding MPEG-2 video wasn't listed. Scrambled packets
(marked so, their data clear) were listed as any other.

A language asked of ffmpeg (`language=fra`) wasn't in the file, and ffprobe gave none.

## Times

- A stream lasts from its first PES time to its last, plus: a frame for video, a frame for AC-3
  and MPEG audio, the packet's samples for LPCM, nothing for DTS, as in transport streams
  (`ts-durations.md`). The file lasts from the earliest first time to the latest of these ends,
  audio's too where there's video.
- The start is negative where the first time is in the clock's last 60 seconds: 8584533818 ticks
  gave 95383.709089 s and 8584535618 gave -59.988600 s, either side of 2^33 less 5,400,000.
- For two VOB files joined end to end, ffprobe gave the longer one's length: 5.92 s for files of
  1.888 and 5.92 s in either order. `ffmpeg` decodes such a file on one timeline: two files of 50
  frames came out 2 s after one another, the second's first frame right after the first's last.
- A PES time belongs to the first frame that starts in the packet; ffprobe gives the frames
  after it, in the same packet, times of its own or none.

- Previews (`-skip_frame nokey` and a `select`) counted their times from the video stream's first
  time, and `-ss` for black frames from the file's, both as in a transport stream
  (`stills.md`): with sound starting 0.725 s before the picture, the first preview was at 0.

## Differences kept

- `r_frame_rate` is an estimate from the times seen. Where packets hold several frames each, as in
  tiny files, ffprobe gave 50/1 and 120/1 for video of 25/1 and 24000/1001, with a stream's end
  moved to match.
- An LPCM stream's last packet is counted at its exact length; ffprobe's was one or two ticks
  (11 to 22 microseconds) shorter in some files.
- MPEG audio has a `bit_rate` from ffprobe, and none from Pieria, as in transport streams.
