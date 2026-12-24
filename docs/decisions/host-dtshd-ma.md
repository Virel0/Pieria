Decision: Extend [host AAC](host-aac.md) and [5.1 AAC](host-aac-51.md)
to a selected DTS-HD Master Audio track. Use `aac:INDEX` for stereo and
`aac51:INDEX` for a 5.1 bed. Require an exact speaker match, 48 kHz,
16 or 24 bits and explicit absence of DTS:X. Keep the same selection
for the initialization map and every cut.

Use the existing lossless decoder. Check the speaker positions and rate
on every block. Refuse a switch to the lossy DTS core, another layout,
damage or missing audio. Never substitute another stream. A successful
initialization map alone cannot prove that a segment will decode.
[Split XLL frames](dts-lossless-buffer.md) are put together again; a
later cut can still contain a form this decoder rejects.

Stage up to eight 1,024-sample frames per channel between the decoder
and encoder, at most 192 KiB of planar floats for 5.1. Keep the absolute
sample clock across batches. The encoder has its own working memory.
Keep all encoded frames private until the cut passes gap, tail, damage
and frame count checks. The host read and output limits still apply.

Why: A player may handle the original video and AAC without a DTS
decoder. These lossy previews preserve the requested speaker positions.
The host should avoid buffering an entire decoded 15-second cut when
an encoder can consume it in smaller batches.

Date: 2026-12-23
