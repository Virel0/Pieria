Decision: The MP3 and AAC decoders are written from observation, as their only definitions are
paid ISO standards (ISO/IEC 11172-3, 13818-3 and 14496-3). Each syntax element's layout is
learned from files that independent encoders make (LAME, ffmpeg's AAC encoder and Apple's
AudioToolbox), run as black boxes, and confirmed with crafted frames. The tables the formats fix
(Huffman code books, scale factor bands, windows, the synthesis filter and the like) are measured:
crafted frames select each entry in known surroundings, two independent decoders (ffmpeg's and
Apple's AudioToolbox) decode them, and an entry is taken only where both agree and every
measurement lands on the same value. The scripts that measure stay in each crate and write the
tables as Rust, as `crates/pieria-dts/src/tables/measure.py` does; `docs/observations/` records
each method. Never used: ISO's text or anyone's transcription of it, FFmpeg's or any other
decoder's source, and tables copied from other documents or typed from memory. AAC-LC comes
first; HE-AAC's SBR and parametric stereo follow.

Why: Pieria writes its own decoders (no MPL-2.0 crates) and uses free specifications only, and
neither format has one. A format's layout and the data that fix its output aren't the
standard's text or any decoder's code, so observing what encoders write and what decoders
output is a fair way to learn them, as `codec-headers-free-specs.md` and `dts-code-books.md`
already do. Requiring two independent decoders to agree guards against learning one decoder's
quirks as the format.

Date: 2026-12-05
