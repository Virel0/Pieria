# Writing MP3 files as ffmpeg does, observed

What ffmpeg 9.0.2's `mp3` muxer and `libmp3lame` encoder write, and what ffmpeg's and Apple's
decoders do with it, where it bears on `pieria convert --to mp3`
(`docs/decisions/mp3-conversion.md`). Learned by running ffmpeg as a black box on synthetic
signals (tones, noise) with Melete's arguments (`-map 0:a:0 -map_metadata 0 -vn -c:a libmp3lame
-b:a K -f mp3`), reading the files byte by byte, and decoding them with ffmpeg (`mp3float`) and
`afconvert` (AudioToolbox), counting samples and finding where the input lands in the output.

## The Info frame

`mp3-gapless.md` reads it; writing it, ffmpeg's muxer, over six files (8 kHz mono at 8 kbit/s,
22.05 kHz stereo at 32, 44.1 kHz stereo at 32 and 320 and by quality, 48 kHz stereo at 128):

- Its bit rate is the stream's own where the frame holds the fields below (128 and 320 kbit/s),
  else the lowest that does: 24 kbit/s for the 8 kHz file, 56 at 22.05 kHz, 64 at 44.1 kHz, and 64
  for the file by quality. No padding, no CRC; the channel mode is the stream's (mono), or stereo
  for a joint stereo stream.
- The side information is all zeros. The main data starts with `Info` (constant bit rate) or
  `Xing` (by quality), then flags 15, the audio frames after this one, the bytes from the Info
  frame's first to the last frame's end (the ID3 tag left out), a 100-entry seek table rising
  from 0 to 255, and a quality of 0.
- Then `Lavc63.1.`, 12 zero bytes, the delay (576 at every rate) and padding in 12 bits each, 4
  zero bytes, the byte count again, and 4 more bytes that change with the file (two 16-bit
  checks, not measured). The rest of the frame is zeros.

## Which decoders trim, by the encoder name

A 1-second 44.1 kHz tone through LAME at 128 kbit/s, 40 frames (46,080 samples untrimmed), its
Info frame's nine name bytes replaced:

| Name | ffmpeg | AudioToolbox |
|---|---|---|
| `Lavc63.1.` (as written) | 44,100 | 44,100 |
| `LAME3.100`, or `LAME` and zeros | 44,100 | 44,100 |
| `Lavf63.1.` | 44,100 | 46,080 |
| `Lavc` and zeros | 44,100 | 46,080 |
| `Pieria` and zeros, `lame3.100`, `LAM`, `Lav`, `GOGO`, zeros | 46,080 | 46,080 |

With `Lavc63.1.` but the last 8 bytes (the byte count and the checks) zeroed, ffmpeg still trimmed
and AudioToolbox didn't; with `LAME` and zeros and those bytes zeroed, both trimmed. So ffmpeg
reads the delay and padding after a name starting `LAME`, `Lavc` or `Lavf`, and AudioToolbox after
`LAME`, or after `Lavc` with its checks right. AudioToolbox didn't trim ffmpeg's own files at
22.05 and 8 kHz (3 s of mono, 67,392 and 25,344 samples for 66,150 and 24,000), where it trimmed
them at 44.1 and 48 kHz.

## Apple's gapless comment

An ID3v2 `COMM` frame (ISO-8859-1, language `eng`) named `iTunSMPB` whose text is
` 00000000 DDDDDDDD PPPPPPPP NNNNNNNNNNNNNNNN` and eight more ` 00000000`, in hex: AudioToolbox
gave exactly N samples, and with D = 576 (the Info frame's delay) for LAME's file, a noise input
landed at sample 0 of the output; with D = 1105 it landed 529 samples early, with 0 it landed 576
late. ffmpeg ignored it, in ID3v2.3 and 2.4 alike.

## The ID3 tag

ffmpeg's muxer writes ID3v2.4 (no flags), each text frame UTF-8 (encoding 3) ended with a zero
byte, in the order the metadata was given, then 10 bytes of padding:

- Names it has a frame for, matched without regard to case: title `TIT2`, artist `TPE1`, album
  `TALB`, album_artist `TPE2`, composer `TCOM`, date `TDRC`, track `TRCK`, disc `TPOS`, genre
  `TCON`, copyright `TCOP`, grouping `TIT1`, language `TLAN`, publisher `TPUB`, performer `TPE3`,
  encoded_by `TENC`, title-sort `TSOT`, artist-sort `TSOP`, album-sort `TSOA`.
- lyrics and compilation as `TXXX` frames named `USLT` and `TCMP`; any other name (comment,
  albumartist, tracknumber, year, isrc, bpm, replaygain_track_gain and the like) as a `TXXX` frame
  named as given.
- encoder dropped; `TSSE` always last, its own name (`Lavf63.1.102`).

## LAME's choices through ffmpeg

- **Sample rate**: the nearest MP3 has. 30 kHz became 32, 40 and 46 kHz 44.1, 25 kHz 24, 13 kHz
  12, 9 kHz 8, 17 kHz 16, 5 kHz 8; 88.2, 96, 100, 176.4 and 192 kHz all 48.
- **Bit rate** (`-b:a`): the nearest the version has, the lower of two as near: at 44.1 kHz 8
  and 20 kbit/s gave 32, 100 gave 96, 150 160, 200 192, 300 and 400 320 (and 144 128,
  `mp3-layout.md`); at 22.05 kHz 20 gave 16, 150 144, 200 and up 160; at 11.025 kHz anything from
  100 up gave 64.
- **Channels**: 5.1 became stereo without `-ac`. From a 16-bit source, ffmpeg folded to 16-bit
  stereo (its log: `s16 -> s16p`), scaled down so no output passes full scale: on independent
  noises in each channel, the left came out 7.7 dB under a plain fold. From a float source it
  didn't scale: the plain fold's level.
