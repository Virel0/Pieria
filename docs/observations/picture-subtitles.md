# Picture subtitles, as observed

How ffmpeg 9.0.2's decoders turn picture subtitles into images, seen by running ffmpeg as a
black box: streams were built from the formats' descriptions, then rendered with
`ffmpeg -copyts -i INPUT -filter_complex '[0:s:0]format=rgba,settb=1/1000000[v]' -map '[v]'
-fps_mode passthrough -frame_pts 1 -c:v png`, which writes the whole video frame with the
subtitle drawn on it at each change, named by its time; times also came from `ffprobe
-show_frames`. No ffmpeg source was read.

## Palette colours (PGS)

- Streams of 42 display sets, each one object of 255 pixels in 255 palette entries, covered
  10,648 Y′CbCr combinations (each of Y, Cr and Cb in 0, 17, …, 255 and 1, 16, 128, 235, 240,
  254) on frames of 720 × 480, 720 × 576, 1024 × 576, 1280 × 719, 1280 × 720 and 1920 × 1080.
- Colours follow BT.709's matrix on frames over 576 lines and BT.601's up to 576, whatever the
  width: 1920 × 576 gave BT.601, 720 × 577 and 640 × 720 BT.709.
- Both are limited range (Y 16 to 235 gives black to white). Factors rounded to 1024ths, summed
  with half of 1024 and shifted down ten bits gave every one of the 10,648 colours exactly, for
  both matrices; exact real arithmetic rounded to nearest missed by one step in 727 (BT.709) and
  715 (BT.601) of them, and any other number of fractional bits from 8 to 20 missed in 176 or more.
- Alpha is the palette's own value, and colours aren't premultiplied by it.

## PGS display sets

- Each display set gives one picture at its composition's time, lasting until the next (ffprobe
  shows an end time of 4294967295 ms, "none").
- A palette segment changes only the entries it lists: after one setting entries 1, 2 and 7, the
  other entries kept their colours.
- Object flag 0x40 marks a forced object: with `-forced_subs_only 1` only that object was drawn.
- A cropped object (flag 0x80) was drawn whole, wherever the cropping rectangle was.
- A composition with no objects, in a normal display set or an epoch start, clears the screen.
- ffmpeg's Matroska muxer stores each display set in one block, without the `PG` header and times
  of a `.sup` file, and without a duration; ffmpeg's MPEG-TS muxer writes PGS as stream type
  0x06 with no descriptor, which ffprobe then reads back as data, and its MP4 muxer refuses PGS.

## DVB display sets

Streams were built from ETSI EN 300 743 in transport streams, and one came from ffmpeg's own
DVB encoder, from the PGS test stream with `-fix_sub_duration`. ffmpeg's sub2video frame was
set to the display's size with `-canvas_size`.

- Each display set gives one picture at its PES packet's time, ending after the page's time-out
  (ffprobe's end time is the time-out in milliseconds; 0 for a time-out of 0).
- CLUT entries go through BT.601's matrix, in the same fixed point as PGS, whatever the display's
  size; T is taken off full opacity, and Y of 0 is transparent.
- The default CLUT contents of clause 10 come out with 16.7 % as 43, 33.3 % as 85, 50 % as 127,
  66.7 % as 170, and summed where a colour mixes them (16.7 % + 33.3 % is 128); 75 %
  transparency is an opacity of 63 and 50 % of 127. That holds only in a family the stream
  defines at least one entry of: a family never defined gave other colours, a ramp (entry n of
  the 8-bit table was n / 2, n, n / 2 with opacity n).
- Map tables, default and redefined, the reduced range of CLUT entries, a display definition's
  window, and an object drawn from its top field alone were all as the standard says.
- 4- and 8-bit pixel strings in a 2-bit region: ffmpeg reported "4-bit pixel string in 2-bit
  region!" and gave no picture for the display set.
- With the non-modifying colour flag, pixels of that colour weren't drawn and the rest of the
  line moved left by as many pixels.
- A region filled with its background but holding no objects wasn't shown, and progressive
  objects (coding method 2) weren't drawn.
- ffmpeg's DVB encoder writes 8-bit pixel strings, full-range CLUT entries, a display definition
  for frames larger than 720 × 576, a time-out of 30 seconds, and a display set clearing the page
  at each picture's end. It writes segments too long for their length field when an object's
  data passes 64 KiB, and its decoder then drops that object.

## DVD sub-pictures

A VobSub pair (`.idx` and `.sub`) was built from the description of sub-pictures and copied into
Matroska with `ffmpeg -c:s copy`; ffmpeg's own encoder made units from the PGS stream with
`-fix_sub_duration`, in Matroska and MP4.

- A unit's picture starts at the delay of its start command's sequence and stops at that of its
  stop command, both in 1024ths of the 90 kHz clock; ffprobe gives them in whole milliseconds,
  rounded down (130 units is 1,479 ms).
- A forced start command (0x00) after a delay was shown from the unit's own time, not after the
  delay. An ordinary start command after 10 units started 113 ms in.
- A unit with no stop command had an end time of 0, and nothing was drawn for it.
- Colours are the palette's, opacity the contrast times 17; contrast 0 is transparent.
- Colour and contrast changes within the area (command 7) changed nothing ffmpeg drew.
- ffmpeg's encoder writes the `.idx` settings' `size:` and `palette:` lines as Matroska's
  CodecPrivate; in MP4 it writes a sample entry `mp4s` in a `subp` track, object type 0xE0 and
  stream type 0x38, with the palette as sixteen entries of a zero byte, Y, Cr and Cb, and the
  frame size as the track's. Reading that MP4 back, ffmpeg's palette differed from the RGB
  palette it wrote by up to four steps, and from Pieria's BT.601 conversion (the fixed point
  above) by one step in 15 of the 16 colours, never more.
- ffmpeg's encoder merges all of a picture's rectangles into one unit covering them, and marks
  the unit forced when any of them was.

## Picture subtitles in containers

- ffprobe names stream type 0x90 `hdmv_pgs_subtitle` when the program's registration descriptor
  says `HDMV`, in 188- and 192-byte transport streams alike; with the registration on the stream
  instead, it reads the stream as unknown data.
- ffprobe names an MP4 track `dvd_subtitle` when its handler is `subp` and its sample entry
  `mp4s` with object type 0xE0 in its `esds`.
