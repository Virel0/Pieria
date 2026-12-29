//! Encoding H.264 video on the processor, written from ITU-T H.264
//! (`docs/decisions/h264-cpu-encoder.md`).
//!
//! [`encode`] runs a job with an [`Encoder`], which takes each picture as a [`Frame`] (4:2:0 at
//! 8 bits, NV12) and gives it back [`Coded`] as an access unit of the byte stream format, in
//! coding order. An IDR picture comes where one is asked for and where a new scene starts; the
//! others are P pictures with up to three B pictures between them, chosen from a look at the
//! pictures that follow. [`Settings::rate`] is a constant quantiser, or a bit rate with a cap and a
//! decoder's buffer. High profile: every intra prediction, inter partitions down to 8x8 with
//! vectors at quarter samples, both transforms, CABAC and the deblocking filter.
//!
//! Threads code macroblock rows in a wave down each picture and across pictures. The stream is
//! the same for any number of them.

#![deny(unsafe_code)]

mod analyse;
mod bits;
mod blocks;
mod cabac;
mod chain;
mod cost;
mod deblock;
mod edge;
mod encoder;
mod even;
mod flow;
mod hold;
mod interp;
mod intra;
mod look;
mod mb;
mod motion;
mod mvpred;
mod params;
mod picture;
mod pixels;
mod plan;
mod plane;
mod propagate;
mod quant;
mod row;
#[allow(unsafe_code)]
mod simd;
mod source;
mod tables;
mod transform;
#[cfg(feature = "twins")]
#[doc(hidden)]
pub mod twins;

pub use encoder::{Coded, Encoder, Frame, Settings, default_threads, encode, encode_described};
pub use pieria_videnc::picture::{Chroma, Shared};
pub use pieria_videnc::rate::Rate;
pub use pieria_videnc::signal::Signal;
