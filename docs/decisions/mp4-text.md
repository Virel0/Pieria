Decision: Accept `subtitles-source STREAM --to webvtt --mp4-timeline`
for plain UTF-8 timed text in an unfragmented MP4 starting at zero.
Use one sample description and the complete subtitle track. Accept
no edits or one normal-speed edit from the beginning of the media,
optionally preceded by an empty edit. Add that delay in movie ticks,
keeping sample times in the track's own clock. Decline unsupported
timing or sample modifiers before sending any WebVTT. Keep the
[host reader](host-reads.md) and its output and sample budgets.

Why: Existing commands use times before edits. Hosts need to
distinguish older helpers that would silently show a delayed track
early. A helper without the new option refuses the request, so the
host can choose another converter. Existing requests are unchanged.

Date: 2026-12-26
