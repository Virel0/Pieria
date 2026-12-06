# Music files as ffmpeg's `ipod` muxer writes them

Melete converts music to ALAC with `ffmpeg -i FILE -map 0:a:0 -map_metadata 0 -vn -c:a alac
-movflags +faststart -f ipod OUT.m4a`. `pieria convert` writes the same kind of file. Its
headers and sample tables come from Apple's QuickTime File Format; the file type's brands and
the tags' layout aren't in that document's own terms (it describes QuickTime's `mdta` metadata,
not this list), so they were written as observed here. No ISO text was consulted.

## Files observed

ffmpeg 9.0.2, with Melete's options, from FLAC, WAV and MP3 files it made from `sine`,
`aevalsrc` and `anoisesrc`: 0.2 s to 3 min, 1 to 8 channels, 8 to 32 bits and floats, tagged with
`-metadata` for every name below and some it doesn't write (`replaygain_track_gain`, `bpm`,
`sort_artist`, `isrc` and others). Each file was walked box by box.

## Layout

- `ftyp`: major brand `M4A `, minor version 0x200, compatible brands `M4A `, `isom` and `iso2`.
- With `+faststart`, `moov` comes next, then an 8-byte `free` box and `mdat`; without it, `free`
  and `mdat` first and `moov` last. Every frame is one sample, in one `mdat`.
- `mvhd` has the track's time scale (the sample rate) and the duration in it; no creation or
  modification times. `tkhd` has flags 3, the duration, alternate group 1 and volume 1.0.
- `edts` holds one `elst` edit: the whole duration from media time 0 at rate 1.0.
- `mdhd` has the sample rate as time scale, the duration and language `und`; `hdlr` is `soun`
  named `SoundHandler`; then `smhd`, `dinf` with one self-contained `url `, and `stbl`.
- `stts` has two entries, every frame but the last at 4,096 and the last at its own length.
  Samples are gathered into chunks of up to 1 MiB: in a 3-minute stereo file the chunks held 32
  to 133 frames and came to 1,040,989 to 1,048,460 bytes. `stsc` gives a new entry only where the
  count of samples in a chunk changes.

## Tags

`udta` holds a full `meta` box: an `hdlr` of type `mdir` with `appl` in its first reserved word
and an empty name, then `ilst`. Each tag is a box named for it holding one `data` box: a 4-byte
type, a 4-byte locale of 0, then the value. ffmpeg writes, in this order whatever order they
were given in:

| Name given | Box | Type | Value |
|---|---|---|---|
| title | `©nam` | 1 | UTF-8 text |
| artist | `©ART` | 1 | text |
| album_artist | `aART` | 1 | text |
| composer | `©wrt` | 1 | text |
| album | `©alb` | 1 | text |
| date | `©day` | 1 | text, as given (`2020-05-01` stays whole) |
| (always) | `©too` | 1 | the writing program (`Lavf63.1.102`) |
| comment | `©cmt` | 1 | text |
| genre | `©gen` | 1 | text |
| copyright | `cprt` | 1 | text |
| grouping | `©grp` | 1 | text |
| lyrics | `©lyr` | 1 | text |
| gapless_playback | `pgap` | 21 | one byte: 1 for `1`, 0 for `yes` |
| compilation | `cpil` | 21 | one byte, the same way |
| track | `trkn` | 0 | 2 zero bytes, the number, the total (0 if not given), 2 zero bytes |
| disc | `disk` | 0 | the same; a value without a number first (`x`) writes no box |

The other names given were left out. FLAC's `TRACKTOTAL` didn't reach `trkn`'s total; `3/12`
did.

## Samples

ffmpeg's ALAC encoder took 16-bit samples from 8-, 12- and 16-bit sources and 24-bit ones from
everything else: 20-, 24- and 32-bit integers and floats. Decoding its files gave a 32-bit
integer source's samples shifted down by 8, and a float `x` as `x · 2^31` rounded to the
nearest integer and held within 32 bits, then shifted down by 8: over 20,086 float values from
−1.2 to 1.2, all came out so.

Channels: ffmpeg's encoder took 3.0, 4.0, 5.0, 5.1 (with the surround pair at the back or the
side), 6.1, 6.1 (back) and 7.1 (wide) by reordering their channels into ALAC's order, its
surround pair taking whichever pair the source had; a mono stream marked as front left, quad,
2.1, hexagonal and 7.1 it mixed into other layouts first. Read with Apple's decoder, which keeps
ALAC's order, each output channel held one source channel's constant in every reordered case.
Streams of 4, 5, 6 and 7 channels whose speakers weren't known (PCM in Matroska) were taken as
4.0, 5.0, 5.1 and 6.1; one of 3 channels came out as stereo.

## Priming

ffmpeg's E-AC-3 and AAC in MP4 start with samples the encoder put before the audio: 256 for
E-AC-3, 1,024 for AAC. A second of 48 kHz sine through `-c:a eac3` into MP4 came out with an
edit list of one edit from media time 256 lasting 48,000 ticks, the media 48,256 long (31 frames
of 1,536 and a last one of 640), and the movie and track headers lasting 48,000; AAC the same
with 1,024 (and a `roll` sample group). A source at 22.05 kHz, resampled to 32 kHz, gave the
edit and the last frame's length for the resampled audio. ffmpeg's decoder skips the priming and
stops at the edit's end. Apple's `afconvert` writes AAC without an edit list.

