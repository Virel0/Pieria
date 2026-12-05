//! Decoding DTS Coherent Acoustics audio to PCM, written from ETSI TS 102 114 v1.6.1. So far
//! the parts the frame decoder is built from: the Huffman code books of D.5, the scalar tables
//! of D.1 to D.3, the 32-band synthesis filter bank and the LFE channel's interpolation of C.3.6,
//! C.3.7 and D.8, and a bit reader, each tested against the specification.

#![forbid(unsafe_code)]
#![allow(
    dead_code,
    reason = "the frame decoder that uses these parts comes in the next pull request"
)]

mod bits;
mod filter;
mod huffman;
mod lfe;
mod tables;
