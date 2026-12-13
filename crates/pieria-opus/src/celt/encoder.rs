//! The CELT encoder's parts (RFC 6716, 5.3), each writing what the decoder's `celt` modules
//! read: the forward transform, the band energies and the bands' shapes, and the analysis that decides what to code (`analysis`, `pitch`).

mod analysis;
mod energy;
mod mdct;
mod pitch;
mod shapes;
