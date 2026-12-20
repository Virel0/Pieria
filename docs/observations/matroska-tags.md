# Matroska tags as ffprobe names them, as observed

ffprobe 9.0.2 was run on Matroska and WebM files ffmpeg 9.0.2 wrote with `-metadata`, and on
files with tags written by hand into a Tags element (RFC 9559, 5.1.8) before the first cluster,
the seek head and cues removed. The files `crates/pieria-probe/tests/files/make.sh` makes
(`book.mka`, `book.webm`, `book-tags.mka`) keep the cases below.

## Which tags are the file's

- The segment's title (`Info`'s `Title`) is `title`.
- Every tag with no track, edition, chapter or attachment UID among its targets is the file's,
  whatever its target level: tags at levels 30, 50 and 70 all came out as format tags.
- A tag targeting a track by its UID is that stream's, not the file's.
- Names are matched in any letter case, a later one taking the place of an earlier one and
  keeping its own spelling: a segment title `SegT`, then a tag `title`, then a tag `TITLE`, gave
  `TITLE` alone with the last tag's value. Two `ARTIST` tags at the same level gave the second;
  `TITLE` at levels 50, 30 then 70 gave the level 70 one.
- When ffmpeg's own tags were removed, ffprobe gave the muxing application as `encoder`; with an
  `ENCODER` tag, that tag's value instead.

## How they're named

- Each tag by its name as written (`NARRATOR`, `ALBUM_ARTIST`, `SUMMARY`, `title`), except
  `PART_NUMBER`, given as `track`, and `LEAD_PERFORMER`, given as `performer`. `TOTAL_PARTS`,
  `DATE_RELEASED`, `DATE_RECORDED`, `SORT_WITH`, `LABEL` and 16 other names were given as
  written.
- A tag in a language other than `und` gets `-` and the language after its name:
  `NARRATOR` in `fre` gave `NARRATOR-fre`.
- A tag nested in another gets its parent's full name and `/` before its own: `TITLE` in `fre`
  holding `SORT_WITH` in `ger`, holding `X`, gave `TITLE-fre`, `TITLE-fre/SORT_WITH-ger` and
  `TITLE-fre/SORT_WITH-ger/X`.
- An empty string value is kept as an empty value.
- ffprobe's `-of flat` writes `-` and `/` in names as `_`; its default writer doesn't.

## What ffmpeg writes

`-metadata` names went into one Tags element with no targets, in capitals (`ALBUM_ARTIST`,
`NARRATOR`, `SHOW`), the title as the segment's title, `track` as `PART_NUMBER`, plus `ENCODER`;
each track got a tag of its own with `ENCODER` and `DURATION`.
