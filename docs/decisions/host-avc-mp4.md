Decision: Extend the [AVC entry rule](host-avc-idr.md) to indexed MP4.
Use the existing host command and honor the movie edit when returning
presentation and decode times. Accept one fixed avc1 description,
a single normal-speed edit or no edits, and an explicit ordered sync
table starting with sample one. Keep the original timescale, colour
and pixel aspect ratio. Refuse transformed pictures at map creation.

Why: A file can mark an open group as a sync sample. An independent
fragment must start at an IDR even if the sample table lists other
pictures. Inspect up to 8 KiB per candidate within the existing 3,000
entry and 24 MiB limits. Keep full access unit validation for each
cut, including direct requests without an earlier index scan.

Fragmented input needs a separate index. Keep it outside this path,
along with unsupported edits and changing sample descriptions. The
host still decides whether it can convert the selected audio and how
much media it can read before falling back.

Date: 2026-12-23
