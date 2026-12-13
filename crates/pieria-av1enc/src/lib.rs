//! Encoding AV1 video on the CPU, written from the AV1 Bitstream & Decoding Process
//! Specification (v1.0.0 with errata 1) alone (`docs/decisions/av1-encoder.md`).
//!
//! So far the parts beneath the encoder: writing the bits of headers, OBUs with the sequence
//! header and a key frame's header, the multi-symbol arithmetic encoder, the default CDFs it
//! starts from and the specification's tables; and IVF framing ([`ivf_header`],
//! [`ivf_frame_header`]).

#![forbid(unsafe_code)]
#![allow(
    dead_code,
    unused_imports,
    reason = "the parts the intra coding is built on, tested here, used once it is added"
)]

mod bits;
mod cdf;
mod ec;
mod ivf;
mod obu;
mod tables;

pub use ivf::{ivf_frame_header, ivf_header};
