//! Encoding H.265 video on the processor, written from ITU-T H.265
//! (`docs/decisions/hevc-cpu-encoder.md`).
//!
//! [`encode`] runs a job with an [`Encoder`], which takes each picture as a [`Frame`] (4:2:0 at
//! 8 or 10 bits) and gives it back [`Coded`] as an access unit of the byte stream format, in
//! coding order. An IDR picture comes where one is asked for; the others are P pictures with up
//! to three B pictures between them. [`Settings::rate`] is a constant quantiser, a bit rate, or a
//! constant quality, which takes more time over fewer bits; [`Encoder::set_speed`] has a
//! stream held to a rate made as fast as it is played, and [`Encoder::describe`] has one say what
//! its samples stand for. Main and Main 10 profiles: coding units of 8 to 64
//! samples, every intra mode, merged and searched motion at quarter samples from one picture a
//! list, transforms of 4 to 32, the deblocking filter and sample adaptive offset.
//!
//! Threads code rows of coding tree blocks in a wave down each picture and across pictures.
//! The stream is the same for any number of them.

#![deny(unsafe_code)]

mod analyse;
mod cabac;
mod choose;
mod control;
mod cu;
mod deblock;
mod described;
mod encoder;
mod finish;
mod flow;
mod hold;
mod inter;
mod intra;
#[cfg(feature = "kernels")]
#[doc(hidden)]
pub mod kernels;
mod look;
mod mvpred;
mod params;
mod picture;
mod pixels;
mod plane;
mod row;
mod sample;
mod sao;
mod scan;
#[allow(unsafe_code)]
mod simd;
mod starts;
mod syntax;
mod tables;
mod tone;
mod transform;
mod trial;
mod worth;

pub use described::{Described, Mastering};
pub use encoder::speed::Speed;
pub use encoder::{Cap, Coded, Encoder, Frame, Rate, Settings, default_threads, encode};
pub use pieria_videnc::picture::{Chroma, Shared};
