//! E-AC-3 (ETSI TS 102 366, annex E): the header and audio frame a frame starts with, and the
//! side information of its blocks. The mantissas, bit allocation and transform are AC-3's.

mod block;
mod bsi;

pub(crate) use block::{Extra, parse as parse_block};
pub(crate) use bsi::{Audfrm, parse as parse_header};

#[cfg(test)]
mod tests;
