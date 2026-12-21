# Stream languages, as ffprobe gives them

ffprobe 9.0.2 was run on files ffmpeg 9.0.2 wrote, some then changed by hand, and its streams'
`language` tags compared with Pieria's.

## AVI

ffprobe gives no stream a language. ffmpeg's writer drops a stream's `language` tag, and none of
these, written by hand, brought one back: the stream header's `wLanguage` (0x0407, 0x040C and
0x0411), and the `INFO` list's `IAS1` to `IAS3`, which came back as the file's tags by those
names. An `ILNG` item came back as the file's `language` tag, not a stream's. So Pieria gives no
AVI stream a language.
