//! Decoding AC-3 audio to PCM, written from ETSI TS 102 366 v1.4.1. So far the parts that work
//! on whole channels: exponents, the parametric bit allocation, and the inverse transform with
//! its window and overlap-add, each tested against the specification.

#![forbid(unsafe_code)]
#![allow(
    dead_code,
    reason = "the frame decoder that uses these parts comes in the next pull request"
)]

mod allocation;
mod bits;
mod crc;
mod exponents;
mod fft;
mod imdct;
mod tables;
