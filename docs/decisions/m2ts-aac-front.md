Decision: Accept AAC LC configurations 3, 4 and 5 in the existing
48 kHz M2TS clip and window paths. Keep configurations 1, 2 and 6.

Why: Each of these fixed ADTS configurations has exactly as many
channels as its configuration number. The TS writer and the fMP4 map
can carry that value unchanged. Configuration 4 includes a centre
surround. It does not represent quad. Keep refusing a changed header,
a program configuration element or an eight-channel interpretation.

Date: 2026-12-26
