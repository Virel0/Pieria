# Tags through ffmpeg's `-map_metadata 0`

Melete converts music with `ffmpeg -i SOURCE -map 0:a:0 -map_metadata 0 -vn` and the target's
encoder and muxer (`flac`, `ipod` for ALAC and AAC, `mp3`). What follows was learned from ffmpeg
9.0.2 as a black box: sources tagged by ffmpeg itself and by hand the way taggers write tags
(FLAC, Ogg Opus, MP3 with ID3v2.4 and ID3v2.3, M4A, WAV, WavPack, Matroska), each converted to
each target, every file's tags read back with ffprobe (`-show_entries format_tags:stream_tags`)
and FLAC's Vorbis comments dumped as written.

## What ffmpeg reads

- **Vorbis comments (FLAC, Ogg):** `ALBUMARTIST`, `TRACKNUMBER`, `DISCNUMBER`, `DESCRIPTION`
  and `COMMENT` read as `album_artist`, `track`, `disc` and `comment`; every other name as the
  file writes it (`TITLE`, `TRACKTOTAL`, `REPLAYGAIN_TRACK_GAIN`). A name given twice comes once,
  its values joined by `;` (`ARTIST=A`, `ARTIST=B` gave `A;B`). `TRACKTOTAL` and `DISCTOTAL`
  stay tags of their own: `TRACKNUMBER=3` with `TRACKTOTAL=12` gave an M4A track of 3, no total.
  A picture (`METADATA_BLOCK_PICTURE`, FLAC's picture block) is read as a video stream, and
  `WAVEFORMATEXTENSIBLE_CHANNEL_MASK` as the channel layout.
- **ID3v2 (MP3):** `TIT2` title, `TPE1` artist, `TALB` album, `TPE2` album_artist, `TCOM`
  composer, `TDRC` date, `TRCK` track, `TPOS` disc, `TCON` genre, `TIT1` grouping, `TCMP`
  compilation, and the frames `docs/observations/mp3-writing.md` lists; ID3v2.3's `TYER` 2024
  with `TDAT` 0305 gave the date `2024-05-03`; a genre `(26)`, `26` or `(26)(13)` gave
  `Ambient`, ID3v1's genre 26 (the 80 names were read one by one), where `(RX)` and `Ambient
  (26)` stayed as written; a `TXXX` frame by its description, and one described as a frame's ID
  (`TCMP`) as that frame; a comment without a description as `comment`, with one (`note`) by its
  description; lyrics without a description as `lyrics-eng`, after their language; another text
  frame by its ID (`TBPM`); of an ID3v2.4 frame's several strings, the first. `TSSE` gave the
  encoder.
- **MP4:** `©nam`, `©ART`, `aART`, `©alb`, `©wrt`, `©day`, `©gen`, `©cmt`, `©grp`, `©lyr` and
  `cprt` as their names, `trkn` and `disk` as `3/12`, `cpil` as `1`; `desc`, `ldes`, `tvsh`,
  `tven`, `tvnn` and `keyw` as `description`, `synopsis`, `show`, `episode_id`, `network` and
  `keywords`, and the integers `tves`, `tvsn`, `stik`, `hdvd` and `pgap` as `episode_sort`,
  `season_number`, `media_type`, `hd_video` and `gapless_playback` in decimal (ffmpeg's own
  `-metadata` names, written into an M4A file and read back); `©nrt`, which some audiobook
  tools write for the narrator, isn't read; and the file type's brand,
  version and compatible brands as tags (`major_brand`, `minor_version`, `compatible_brands`),
  which `-map_metadata 0` then copied into FLAC and MP3 files as if they were tags.
- **Ogg:** the comments are the stream's, not the file's, so `-map_metadata 0` copied none: an
  Opus file with 14 tags came out with only the encoder's.
- **WAV, WavPack and Matroska:** their RIFF `INFO`, APEv2 and Matroska tags were read and copied.

## What ffmpeg writes

- **FLAC:** a Vorbis comment block, vendor `Lavf` and its version, each tag by its name but
  `album_artist`, `track`, `disc` and `comment`, written `ALBUMARTIST`, `TRACKNUMBER`,
  `DISCNUMBER` and `DESCRIPTION`; then `encoder=Lavf…`; then 8,192 bytes of padding.
  ReplayGain and every other tag kept.
- **M4A (ALAC and AAC):** only the 16 names `docs/observations/m4a-writing.md` lists; ReplayGain
  and every other tag dropped.
- **MP3:** ID3v2.4 as `docs/observations/mp3-writing.md` says, ReplayGain in `TXXX` frames.
- **Pictures:** none, in any target: `-map 0:a:0` maps no picture stream.
