//! What every part of Pieria shares: where the bytes come from ([`Source`], and [`Buffered`] for
//! many small reads), how much a file may make Pieria do ([`Limits`]), what goes wrong
//! ([`Error`]), time ([`TimeBase`]), and decoded audio ([`audio`]).

#![forbid(unsafe_code)]

pub mod audio;
mod buffered;
pub mod buffers;
mod error;
mod limits;
mod source;
mod time;

pub use buffered::{Buffered, WINDOW};
pub use error::{Error, Limit};
pub use limits::Limits;
pub use source::{Source, read_exact_at};
pub use time::TimeBase;
