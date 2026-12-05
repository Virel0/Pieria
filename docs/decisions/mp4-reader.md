Decision: Pieria reads MP4 and QuickTime with its own reader, `pieria-mp4`, written from free
specifications only: Apple's QuickTime File Format for atoms and the movie, track, media and
handler headers, the edit list and language codes; 3GPP TS 26.244 (table 6.2) for video sample
entries; and ETSI TS 102 366 (annex F.3) for audio sample entries, which it states are identical
to ISO's AudioSampleEntry. QuickTime's version 1 and 2 sound descriptions, and the `wave`
atom where QuickTime keeps a codec's configuration, come from Apple's pages on them; the one
field of version 2 that Apple's field list leaves out, its 64-bit sample rate, was placed by
observation (`docs/observations/quicktime-sound-v2.md`). Movie fragments, which only ISO's
standard defines, are read as observed in two independent writers' files
(`docs/observations/mp4-fragments.md`), the clean-room method
`docs/decisions/codec-headers-free-specs.md` set for configuration records and AAC. Version 1
headers (64-bit times)
aren't described in these, so they're refused as unsupported, and Melete falls back to ffmpeg
for such files. A codec's configuration atoms are kept as they are, for the codec headers to
read.

Why: ISO/IEC 14496-12, the standard that defines the format in full, is paid, and the free
specifications cover what Pieria needs short of the 64-bit versions. The mp4-atom crate was
vetted first. It is permissive, maintained, free of unsafe code, and survived 12.7 million
fuzzed inputs without a crash, but it drops atoms it doesn't know, so Dolby Vision's dvcC and
dvvC would be lost; it doesn't read ALAC; it logs through the tracing crate, where Pieria
doesn't log; and it has no limits or file offsets in its errors.

Date: 2026-12-04
