//! E-AC-3 (ETSI TS 102 366, annex E): the header and audio frame a frame starts with, and the
//! side information of its blocks, and the adaptive hybrid transform. The mantissas, bit
//! allocation and transform are otherwise AC-3's.

pub(crate) mod aht;
mod block;
mod bsi;

pub(crate) use block::{Extra, parse as parse_block};
pub(crate) use bsi::{Audfrm, parse as parse_header};

#[cfg(test)]
mod tests;
