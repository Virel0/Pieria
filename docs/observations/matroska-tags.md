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

## Tags in languages

`crates/pieria-probe/tests/files/tags-languages.mka`, made by `make.sh`, keeps these cases, with
what ffprobe gave in `tags-languages-ffprobe.txt`:

- The language is the older `TagLanguage` element's, as written: `fre`, `fr`, `FRE` and `fr-CA`
  gave `-fre`, `-fr`, `-FRE` and `-fr-CA`. `und` and an empty one gave no suffix; `UND` did.
- `TagLanguageBCP47` changed nothing: alone it gave no suffix, and beside `TagLanguage`, before
  or after it, the older element's stood (`ger` with `fr` gave `-ger`).
- A tag in a language whose `TagDefault` is written as 1 comes twice, without the suffix and
  with it: `TITLE` in `eng` gave `TITLE` and `TITLE-eng`. With `TagDefault` 0, or none, though
  RFC 9559's default is 1, it comes with the suffix alone.
- A tag nested in one that comes twice comes under both names.
- `PART_NUMBER` and `LEAD_PERFORMER` are renamed only as a whole name, in any letter case:
  `PART_NUMBER` in `fre` gave `PART_NUMBER-fre`, with `TagDefault` 1 `track` too; one nested in
  `ALBUM` gave `ALBUM/PART_NUMBER`, and one with `X` nested in it `track` and `PART_NUMBER/X`.

ffmpeg's writer takes a language off the end of a name: `-metadata summary-fr=x` was written as
`SUMMARY` in `fre`, which ffprobe gave as `SUMMARY-fre`; so did `summary-fre` and `summary-fra`,
and `abc-de` gave `ABC-ger`. `x-zz` and `sort-order` stayed whole names.
