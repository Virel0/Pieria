Decision: Decode a DTS-HD file's first STRMDATA payload through the existing native
DTS decoder. Use the same bounded directory walk as the probe. Honour the first
presentation's priming and playable sample counts when supplied. Probe duration
continues to include padding. Read at most 64 KiB at once from the host's
Source and stop at the declared end of the audio payload.

Refuse broken framing, damaged extensions and a stream that loses its XLL after
lossless audio begins. A complete decode has to reach the declared sample count
when supplied. A caller may still stop early. Existing limits on the underlying
decoders apply, including DTS Express stereo output and DTS:X bed decoding.
This wrapper starts decoding at the beginning even for a time window.

Why: Authoring headers and trailing metadata are outside the coded stream.
Feeding the frame bytes directly to the decoder preserves the fixed-point core
needed for lossless residuals. A lost frame would shift the author's trim
boundaries. The observations in `docs/observations/dts-hd-files.md` describe
the timings and how the PCM comparisons were made.

Date: 2026-12-22
