Decision: Extend [MP4 text on the movie timeline](mp4-text.md) to
one complete styl box per cue, containing up to sixteen ordered,
non-overlapping runs. Preserve bold, italic and underline against a
plain default face. Require the same font, size and colour. Decline
other modifiers, incomplete boxes and ambiguous character offsets
before sending the first cue. Leave requests without the movie clock
unchanged.

Why: The existing subtitle writer can render these faces. A host can
safely use its result when text positions count the same in Unicode
scalars and UTF-16 code units. Decline a styled cue when these counts
differ. The renderer checks the runs for every character, so limit
their number independently of the sample and output byte budgets.

Date: 2026-12-26
