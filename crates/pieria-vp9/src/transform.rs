//! The inverse transforms (8.7).

#[cfg(any(test, feature = "twins"))]
pub(crate) mod book;
pub(crate) mod fast;
mod num;

pub(crate) use fast::inverse;
