Decision: The probe's report states what the file and its codecs' headers say, and nothing it
can't tell. Each stream's details come from its codec's own headers first and the container's
fields second. Speakers use one mask for every codec, with the bit order of DTS-UHD's channel
mask (ETSI TS 103 491, table B-5); each codec's layout maps onto it only where its specification
names the positions, so AAC gives a channel count but no speakers. A frame duration stored in
whole nanoseconds is read as the standard video rate within 0.01% of it. Bit depth is given only
for codecs that have one (PCM, FLAC, ALAC, TrueHD, DTS). Atmos is true or false where it can be
told (E-AC-3's joint object coding, and TrueHD's two observed fields when they agree) and
unknown otherwise, and DTS:X isn't told apart from DTS-HD Master Audio yet.

Why: Melete and Mneme act on these fields, choosing what plays directly and what's converted, so
a guess presented as a fact would do more harm than a gap. A gap is filled by asking ffprobe for
that stream, as the plan's fallback does, until the observation of DTS:X's signal has enough
sample files behind it.

Date: 2026-12-04
