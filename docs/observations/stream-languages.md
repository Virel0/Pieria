# Stream languages and Matroska's roles, as ffprobe gives them

ffprobe 9.0.2 was run on files ffmpeg 9.0.2 wrote, some then changed by hand, and its streams'
`language` tags and dispositions compared with Pieria's. `make.sh` in
`crates/pieria-probe/tests/files` makes `labels-roles.mkv` and `labels-languages.ts`, which keep
the cases both give alike; `labels-untold-ffprobe.txt` is ffprobe's list of them.

## Matroska

| The track's language | ffprobe | Pieria |
|---|---|---|
| `Language` `und` | none | none |
| `Language` of three NULs, or of one | none | none |
| no language element | `eng`, RFC 9559's default | `eng` |
| `Language` of no bytes | `eng` | none |
| `LanguageBCP47` `de` without `Language` | `eng` | `de` |

The last two differ: Pieria reads the BCP 47 element, which RFC 9559 puts before the older one,
and takes an element of no bytes as an empty language.

`FlagCommentary`, `FlagHearingImpaired` and `FlagVisualImpaired` are ffprobe's `comment`,
`hearing_impaired` and `visual_impaired` dispositions.

## Transport streams

A stream's language is its ISO 639 language descriptor's: ffprobe gives `und` as written, where
Pieria gives none; three NULs, and a stream without the descriptor, give none in both.

## AVI

ffprobe gives no stream a language. ffmpeg's writer drops a stream's `language` tag, and none of
these, written by hand, brought one back: the stream header's `wLanguage` (0x0407, 0x040C and
0x0411), and the `INFO` list's `IAS1` to `IAS3`, which came back as the file's tags by those
names. An `ILNG` item came back as the file's `language` tag, not a stream's. So Pieria gives no
AVI stream a language.
