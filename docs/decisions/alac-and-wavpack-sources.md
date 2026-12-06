Decision: The ALAC and WavPack decoders are written from the formats' published documents where
those are enough, and from observation where they aren't. WavPack's comes from its author's
published file format document. ALAC has no written specification, only the description of its
setup data (the "magic cookie") that Apple publishes beside its open-source codec, so the rest
of its layout is learned from files that independent encoders make (ffmpeg's and Apple's
AudioToolbox), confirmed with crafted frames, and recorded in `docs/observations/`. Apple's
codec source isn't read. Both formats are lossless, so each decoder must match the encoders'
input, and ffmpeg's and AudioToolbox's output, sample for sample.

Why: Pieria writes from free published specifications, and observes formats where there are
none, as `codec-headers-free-specs.md` and `mp3-and-aac-sources.md` do. A lossless format leaves
no room for interpretation: the original samples check every observed detail exactly.

Date: 2026-12-06
