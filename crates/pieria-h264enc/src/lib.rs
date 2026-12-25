//! Encoding H.264 video on the processor, written from ITU-T H.264
//! (`docs/decisions/h264-cpu-encoder.md`).
//!
//! [`encode`] runs a job with an [`Encoder`], which takes each picture as a [`Frame`] (4:2:0 at
//! 8 bits, NV12) and gives it back [`Coded`] as an access unit of the byte stream format: an IDR
//! picture where asked for, else a P picture predicted from the one before, at the [`Settings`]'
//! quantiser. High profile: every intra prediction, inter partitions down to 8x8 with vectors at
//! quarter samples, both transforms, CABAC and the deblocking filter.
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
mod flow;
mod interp;
mod intra;
mod mb;
mod motion;
mod mvpred;
mod params;
mod picture;
mod pixels;
mod plane;
mod quant;
mod row;
mod tables;
mod transform;

pub use encoder::{Coded, Encoder, Frame, Settings, encode};
