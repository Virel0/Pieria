Decision: `pieria_subs::VobSub` decodes DVD subtitles (sub-picture units) from Matroska's
`S_VOBSUB` and MP4's `mp4s` tracks. DVD's specification isn't public; the decoder is written from
these public descriptions, and from ffmpeg run as a black box where they leave a choice open
(`docs/observations/picture-subtitles.md`); no decoder's source was read:

- The sub-picture unit, its control commands and run-length code: "DVD-Video Information:
  Sub-picture", http://dvd.sourceforge.net/dvdinfo/spu.html
- Matroska's subtitle notes for `S_VOBSUB` (the `.idx` settings as CodecPrivate, one unit a
  block), https://www.matroska.org/technical/subtitles.html
- MP4's carriage, observed in ffmpeg's files: sample entry `mp4s`, object type 0xE0, and sixteen
  palette entries of a zero byte, Y, Cr and Cb as the decoder configuration.

Each packet is one unit. Its control sequences are read in order until one points at itself
or back: the first start command (forced or not) starts the picture at its sequence's delay, in
1024ths of the 90 kHz clock, and the first stop after it ends it; later starts and stops aren't
shown. A unit never started gives no picture. A unit never stopped lasts the packet's duration
where the container gives one, else until the next picture. Colour and contrast commands pick
four of the track's sixteen colours and their opacities (a contrast of n is n × 17, 0 fully
transparent); colour and contrast changes within the area (command 7) are passed over. The
palette is the `palette:` line of the `.idx` settings, or the MP4 configuration's Y′CbCr through
BT.601's matrix; the frame is the `size:` line's, or the MP4 track's size, or 720 × 576 when
neither is given. The `.idx` settings' custom colours aren't read. A forced start marks the
picture's rectangle forced. The area's pixels are held within `Limits`.

Where Pieria and ffmpeg differ: a forced start after a delay starts there (ffmpeg starts it with
the unit); a unit never stopped lasts until the next picture (ffmpeg gives it no time, so draws
nothing); MP4 palettes differ by at most one step in a channel, as ffmpeg's conversion from
Y′CbCr rounds differently; times are kept to the nanosecond (ffmpeg's to the millisecond).

Why: DVD rips carry these subtitles, and Melete and Mneme need them as pictures with times. The
community description is complete for what players show; where it leaves things open, ffmpeg's
choices keep what players show today.

Date: 2026-12-10
