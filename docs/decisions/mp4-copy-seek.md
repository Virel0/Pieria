Decision: For a transcode of a known-size MP4 starting part way into
the file with copied audio, walk the sample tables and any fragment
headers from the start. Advance the same sample clock as a full copy,
including edits and priming. Use the stored placement time rounded
to nanoseconds to skip the leading payloads strictly before the cut. Still charge
each skipped frame and byte to the copy budget and check the allocation
limit and file bounds. Other containers keep the original reading path.

Why: Audio carried with a video transcode can be timed from the index
alone. Reading the bytes of every earlier frame can make a remote seek
cost the entire movie. Restarting the clock at the first audible frame
can change rounding or shift an AAC packet across a segment boundary.
The host may still need to supply pages shared with video and metadata.
This operation does not verify the contents of skipped frames.

Date: 2026-12-26
