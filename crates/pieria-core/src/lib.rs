//! What every part of Pieria shares: where the bytes come from ([`Source`]), how much a file
//! may make Pieria do ([`Limits`]), what goes wrong ([`Error`]), and time ([`TimeBase`]).

#![forbid(unsafe_code)]

mod error;
mod limits;
mod source;
mod time;

pub use error::{Error, Limit};
pub use limits::Limits;
pub use source::{Source, read_exact_at};
pub use time::TimeBase;
