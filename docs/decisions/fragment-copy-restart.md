Decision: Resolve an MP4 copy restart against the chosen track's sync samples in the movie
tables first, then its fragments. Require the exact presentation tick after the edit shift.

Why: A fragmented MP4 can have empty movie tables. Its keyframe report still includes sync
samples from fragments, and a later HLS segment must be able to start at the same sample.
The existing bounded fragment iterator supplies offsets without loading earlier video data.

Date: 2026-12-21
