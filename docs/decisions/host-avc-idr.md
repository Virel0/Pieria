Decision: Refine the entry rule for [AVC with 7.1 AAC](host-avc-aac-71.md).
Require an IDR at the start of every independent fragment. Within that
fragment, keep cued non-IDR I pictures in decode order and mark only
the first picture as a sync sample. Still check the complete slices
and parameter sets before sending a fragment.

Offer `keyframes-source STREAM --avc-idr` for indexed AVC Matroska with
the same response type as the ordinary command. Read a prefix of the
cluster at each cue. Match the actual block, track and timestamp and
inspect the first coded slice after skipping length-prefixed metadata.
Cues are candidates. A later full-picture check can still fail.

Why: An open group can contain pictures that reference the previous
group. A player seeking to a cued I picture without those references
can show corruption. An IDR clears references so that each cut can
stand alone. Preserve the ordinary cue list for other uses.

Bound the scan to 3,000 cues and 24 MiB of prefixes, at most 16 KiB
per cluster read. Reject unsupported encryption, compression, lacing,
unavailable prefixes, unordered cues or a leading open group. A host
must enforce its own source budget, duration and fragment limits and
keep a fallback when no safe playlist fits.

Date: 2026-12-23
