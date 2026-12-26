Decision: Offer bounded HEVC M2TS remuxing through the same host pipes
and provisional schedule as AVC. Append `--m2ts-hevc-window` to
`schedule-source 0 1`, `init-source 0 1` and
`fragment-source 0 1 START END SEQUENCE`. Request consecutive schedule
points, using `first` and `end` at the edges and a positive sequence
number. The initialization map describes hvc1 and AAC. Each fragment
has one closed group, one complete slice per picture and one audio run.

Why: An independent seek must have the configuration and colour signal
even when the player starts late. Require progressive square-pixel 4:2:0
Main or Main 10, limited range with explicit BT.709 for SDR or 10-bit
BT.2020 for PQ or HLG. Copy the opening parameter sets into hvcC and
the colour description into nclx. Preserve prefix mastering and light
level messages in PQ samples and their mdcv and clli boxes in the map.
Every IDR must repeat the same parameter sets and static metadata.
Decline CRA, leading pictures, Dolby Vision, registered dynamic metadata,
unknown messages and changes of configuration. No tone mapping or
conversion occurs.

Keep the existing clock and transport checks. Shift both tracks ten
seconds to leave room for decode preroll. The schedule reads 6 MiB
at the start and 1.5 MiB at the end. A cut has a separate opening,
bounded seek probes and a packet window of at most 12 MiB including
lead and lookahead. Individual pictures must fit 1 MiB. Output may
not exceed 16 MiB. A burst that exceeds a limit can still stop playback
after a successful schedule. The helper never opens a path or connects
to the source directly.

Date: 2026-12-25
