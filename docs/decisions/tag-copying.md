Decision: `pieria convert ... --copy-tags` copies the source's tags into the file it writes, as
Melete's `-map_metadata 0` has ffmpeg copy them, for every target (`flac`, `alac`, `aac`, `mp3`, `opus`);
tags given with `--tag` follow them and win for the same name. `pieria_probe::tags::read` reads
them, named as ffmpeg's demuxers name them (`docs/observations/tag-copying.md`): Vorbis comments
of FLAC files and of an Ogg file's first stream (Vorbis, Opus or FLAC), the ID3v2 tag at an MP3
file's start (versions 2.2, 2.3 and 2.4, written from id3.org's documents), the APE tag at a Monkey's Audio
or Musepack file's end
(`docs/observations/ape-tags.md`), and an MP4 file's
metadata items (`pieria_mp4::items`, Apple's QuickTime File Format), each with ffmpeg's renamings
and quirks as observed: repeated Vorbis names joined by `;`, ID3v2.3's year and day as one date,
ID3v1 genre numbers as names, comments and lyrics named as ffmpeg names them; ID3 frames' grouping
identity bytes are stepped over, and an ID3v2.2 tag marked compressed (a scheme the format never
defined) or any tag larger than the limits allow is left unread, as a damaged one is. A name that
comes again is found by its lower case in a map, so tags gather in time proportional to their
number, and the writers merge names the same way. Each target writes
them as ffmpeg's muxer does: FLAC every tag as a Vorbis comment (`ALBUMARTIST`, `TRACKNUMBER`,
`DISCNUMBER` and `DESCRIPTION` for `album_artist`, `track`, `disc` and `comment`, other names in
capitals, `ENCODER=Pieria` last, no padding), M4A its 16 names (`audio-conversion.md`), MP3 its
frames and `TXXX` (`mp3-conversion.md`), Opus each name once with its last value as a comment,
renamed as for FLAC but in the letter case given (`opus-conversion.md`). No picture is written, as Melete's command maps none.

Three things ffmpeg does aren't copied. An Ogg file's comments are copied, where ffmpeg copies
none (they are the stream's, which `-map_metadata 0` doesn't take). An MP4 source's file type
brand, version and compatible brands aren't tags, where ffmpeg writes them into FLAC, MP3 and Opus
files as `major_brand` and the like. The source's encoder isn't kept: each writer names Pieria.
Not read yet: Matroska's tags, MP4 metadata in QuickTime's `mdta` keys (what ffmpeg writes with
`use_metadata_tags`) and lyrics with a description; their sources convert without those tags.

Why: Melete's conversions keep a track's tags today, and devices show them; reading them from the
file, as ffmpeg does, keeps a conversion independent of what Melete's database holds. Matching
ffmpeg's names keeps what a device shows the same. On 6 test sources (ffmpeg's own tags and
taggers' FLAC and ID3v2.3 conventions) times 5 targets, the tags Pieria wrote, read back, equal
what ffprobe read of ffmpeg's conversions in all 30, setting aside the three differences above;
ffprobe read the same tags as `pieria_probe::tags::read` from all 6 sources. Copying an Ogg file's
comments fixes a loss in Melete's command rather than repeating it; brand fields and an old
encoder's name describe the old file, not the music.

Date: 2026-12-13

Decided 2027-01-01: WAV (RF64 and BW64 too), AIFF and WavPack files keep their tags, named as ffmpeg
names them (`docs/observations/wav-aiff-wavpack-tags.md`): `INFO` texts, the broadcast extension, AIFF's
text chunks, an ID3v2 tag in a chunk of its own, WavPack's APE tag and an ID3v1 tag after it. The
probe's report gives them too.

- **The ID3v2 tag wins** over an `INFO` list or AIFF's texts, and those over the broadcast extension,
  name by name, wherever in the file they are; of two of a kind, the later. An empty value never
  takes the place of one that isn't. Why: ID3v2 says how its text is coded and holds every name,
  where `INFO` texts often are a poorer copy in an old character set; and what ffmpeg picks changes
  with the number of tags.
- **WavPack's APE tag wins** over the ID3v1 tag, which cuts texts at 30 characters and gives only the
  names the APE tag leaves out. ffmpeg drops the APE tag there.
- **Text with no character set** (`INFO`, `bext`, AIFF, ID3v1) is UTF-8 where it can be, a character cut
  off by a field's end left out, else Windows-1252, what Windows' taggers write. ffmpeg passes the
  bytes on, which no player shows right. Old AIFF files in Apple's own early character set get some letters wrong.
- **Numbered genres** have their names up to 191, in ID3v2 tags too.
- **An empty text** isn't written in an M4A file, as in ffmpeg's: a player would show it in place of
  the file's name.

The sound isn't read for its tags: a test counts under 200 bytes read of a 3 GB file. Chunks are
listed up to 65,536 of them, or to the first whose name isn't printable ASCII, and together those
read may take what one allocation may. Of 380 conversions compared with ffmpeg's, the differences
are the ones listed in the observations. WavPack's covers and pictures in ID3v2 chunks aren't in the
report.
