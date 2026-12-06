# MP3's Info frame and gapless trimming, observed

LAME and ffmpeg's MP3 muxer put a frame of no audio first: its main data starts, right after the
side information, with `Info` (CBR) or `Xing` (VBR). `pieria_mp3::Info` reads it as observed
here, from files LAME 4.0's command line and ffmpeg 9.0.2's `libmp3lame` made of tones of 10,000,
22,050, 44,100 and 50,001 samples at 44.1 kHz (8 files), against the samples ffmpeg's decoder
gives for them.

- After the tag come 4 bytes of flags, 15 in every file; then, as each flag is set, a frame count
  (flag 1: 4 bytes, the number of frames after this one in every file), a byte count (flag 2,
  4 bytes), a 100-byte seek table (flag 4) and a quality (flag 8, 4 bytes).
- Then a 9-byte encoder name: `LAME4.0` from LAME, `Lavc63.1.` from ffmpeg.
- 21 bytes after the name's start, 3 bytes hold two 12-bit numbers: 576 in every file, and
  944, 1566, 1404 and 1263, which is the frames times 1152 less 576 less the input's samples
  each time: the encoder's delay and padding.
- ffmpeg's decoder gives exactly the input's samples for every file (frames × 1152 − delay −
  padding), and they are the samples from (delay + 529) on of the frames decoded without
  trimming, within 4e-7 (two files compared sample by sample). 529 is also how many samples
  AudioToolbox's output runs ahead of ffmpeg's untrimmed output (`mp3-layout.md`): both leave
  out the same decoder delay.

Pieria trims the same way where the name starts `LAME` or `Lavc`, and where it is `Pieria`, its
own encoder's, which writes these fields in the same places (`mp3-writing.md`); other names' bytes
there weren't observed, so their files aren't trimmed. In Matroska and MP4, `pieria-audio` cuts MP3 as
it cuts other codecs there, MP4's last frame to the sample tables' time as for AC-3, and gives the
same sample counts as ffmpeg (its file tests, 16,000 samples from each of ffmpeg's MP3 file,
Matroska and MP4 of the same 0.5 s at 32 kHz).
