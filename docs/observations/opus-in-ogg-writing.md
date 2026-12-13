# Ogg Opus files as ffmpeg writes them

Melete converts music to Opus with `ffmpeg -i FILE -map 0:a:0 -map_metadata 0 -vn -c:a libopus
-b:a 160k -f ogg OUT.opus`. RFC 7845 defines the file; how ffmpeg pages it and names the tags it
copies isn't in the RFC, so it is recorded here, from ffmpeg 9.0.2 with libopus 1.6.1 as a black
box. Each file was read page by page.

## Files observed

Sines from `-f lavfi -i sine` at 44.1 and 48 kHz, 1 and 3.3 seconds, mono and stereo, at 64 and
160 kbit/s; tagged with `-metadata` for `title`, `artist`, `album_artist`, `album`, `date`,
`track` (`3/12`), `disc` (`1/2`), `genre`, `comment`, `composer`, `copyright`, `lyrics`,
`compilation`, `encoder`, `replaygain_track_gain`, `grouping`, `gapless_playback`,
`description` and `MUSICBRAINZ_TRACKID`.

## Pages

- Page 0: the 19-byte `OpusHead` alone, flag 2 (first), granule position 0. Version 1, the
  channels, pre-skip 312, input rate 48000 (also for a 44.1 kHz source, which ffmpeg resampled
  before the encoder), gain 0, mapping family 0.
- Page 1: the `OpusTags` alone, granule position 0.
- Audio: 50 packets of 20 ms to a page, the granule position at each page's last packet counted
  with the pre-skip: 48000, 96000, 144000 for a 3.3 s stereo file; the last page, flag 4 (last),
  at 158712, the 158,400 samples of the input plus 312.
- One logical stream; its serial number changes from run to run.

## Comments

The vendor string is ffmpeg's library version (`Lavf63.1.102`). The first comment is
`encoder=` with ffmpeg's codec library and `libopus`, whatever `encoder` was given; then every
other tag in the order given, by its name as given except four: `album_artist` becomes
`ALBUMARTIST`, `track` `TRACKNUMBER`, `disc` `DISCNUMBER` and `comment` `DESCRIPTION`. A
`description` given as well is written as it is, after. Values are written as given
(`TRACKNUMBER=3/12`, `replaygain_track_gain=-3 dB`).

## Lengths

A 44.1 kHz source of 1 s decoded (`-c:a libopus`) to exactly 48,000 samples; a 33.68 s one to the
same 1,616,809 samples as Pieria's conversion of it. ffmpeg's own Opus decoder and libopus gave the
same counts.
