Decision: Pieria covers what Melete, Mneme and Aoide use, and nothing more: the containers,
codecs and subtitle formats those apps meet, and the jobs Melete runs ffmpeg for today. Formats
none of them needs stay out. That includes writing its own AAC encoder, so Melete can stop using
ffmpeg entirely.

Why: Being one ecosystem lets every part be tuned for the others: the server reads a file with
the same code the player uses, work happens once where it is cheapest, and the interfaces fit
these apps instead of every possible caller.

Date: 2026-12-04
