### Added

- `pieria-mkv` reads chapters (editions, nested chapters, titles in each language), tags
  (targets, nested tags, text and bytes) and the list of attachments. Cues (`read_cues`) and an
  attachment's bytes (`read_attachment`) are read only when asked for, so fonts never sit in
  memory unasked. Cues and tags written after the clusters are found through the seek head.

### Fixed

- Element ID 0x80 (a chapter's title) is read, as RFC 9559 made it legal; it was refused as
  reserved under RFC 8794's original rule.
