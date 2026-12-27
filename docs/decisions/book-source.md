Decision: A host can ask for `book-source` over the same pipes as
`probe-source`. It returns the same JSON only when one complete, understood
tag area agrees with the report. Keep the answer private. It may include
names, tags and chapter titles. A failure returns no report.

Read at most 512 KiB for the extra user data or comment check. Skip payloads
and MP4 tracks by length, as a long book's sample tables take megabytes.
Accept ordinary MP4 text items and verify Nero chapter times and titles
against the report. Decline uncommon boxes, duplicate values, cover art,
cuesheets, partial tag lists and unrecognised names. Verify UTF-8 in text. A
host must still check tracks, chapter coverage and the metadata required by
its own importer.

Why: Ordinary tag readers may return a useful prefix after a damaged item.
A missing author or title could silently identify a different book.
No tag in a file authenticates its contents.

Date: 2026-12-26
