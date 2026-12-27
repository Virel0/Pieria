Decision: Use the ALAC decoder's existing cookie parser during probing.
Use the atom body in MP4 and QuickTime, and the codec private data in
Matroska. Share the speaker order with the decoder. Leave the mask
unknown for unrecognized orders. If setup is missing or the parser
rejects it, retain the existing container fields.

Why: The 16.16 rate in an MP4 audio sample entry cannot describe
96 or 192 kHz. Some muxers put 48 kHz there. The codec setup has the
actual rate in a 32-bit field and gives the depth and channel count
even when the container supplies placeholders.

Date: 2026-12-26
