//! The CELT encoder's parts (RFC 6716, 5.3), each writing what the decoder's `celt` modules
//! read: the forward transform, the band energies and the bands' shapes.

mod energy;
mod mdct;
mod shapes;
