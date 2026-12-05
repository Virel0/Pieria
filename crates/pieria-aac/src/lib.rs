//! AAC, the format ISO/IEC 14496-3 defines and sells, learned without it: its tables were
//! measured with crafted frames decoded by two independent black-box decoders, ffmpeg's and
//! Apple's AudioToolbox, and taken only where both agree
//! (`docs/decisions/mp3-and-aac-sources.md`). [`tables`] holds them; the decoder that uses them
//! follows. `docs/observations/aac-tables.md` says how each table was found, and
//! `docs/observations/aac-syntax.md` how the frames that measured them were built.

#![forbid(unsafe_code)]

pub mod tables;
