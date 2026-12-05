//! What every part of Pieria shares: where the bytes come from ([`Source`], and [`Buffered`] for
//! many small reads), how much a file may make Pieria do ([`Limits`]), what goes wrong
//! ([`Error`]), time ([`TimeBase`]), decoded audio ([`audio`]), and how many threads a job may
//! use ([`Threads`]) with the [`pipeline`] that runs its stages on them.

#![forbid(unsafe_code)]

pub mod audio;
mod buffered;
pub mod buffers;
mod error;
mod limits;
pub mod pipeline;
mod source;
mod threads;
mod time;

pub use buffered::{Buffered, WINDOW};
pub use error::{Error, Limit};
pub use limits::Limits;
pub use source::{Source, read_exact_at};
pub use threads::Threads;
pub use time::TimeBase;
