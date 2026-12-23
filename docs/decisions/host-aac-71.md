Decision: Accept `aac71:INDEX` on init-source and fragment-source for
HEVC. Keep the [host AAC](host-aac.md) limits and absolute frame clock.
Stage at most eight frames of eight sample planes (256 KiB) and encode
AAC LC with a target average of 512 kbit/s.

Require a matching 16- or 24-bit 48 kHz TrueHD or DTS-HD Master Audio
track with an explicit absence of Atmos or DTS:X respectively. Require
a speaker mask with centre, front pair, side pair, rear pair and one LFE.
Accept a generic surround pair as sides only when accompanied by a
distinct rear pair. Check the decoded positions on each block and put
the planes in that order. Reject duplicates, extra heights, wide pairs,
changes and missing information. Hosts should check the initialization
map and a fragment before offering this conversion. A later damaged
packet can still fail a cut. Keep the original available.

Why: [Observed decoders](../observations/aac-decoding.md) agree on
the positions of side and rear speakers in configuration 12. Write
that configuration in AudioSpecificConfig. ADTS has only three bits.
The low-level encoder's explicit ADTS option uses configuration 7 as
observed with Apple's encoder. Players differ in their interpretation
of that layout. Never choose it in a host segment, even for a 7.1
request. Leave MPEG-TS to the host's existing alternative.

Date: 2026-12-23
