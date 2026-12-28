//! The inverse transforms (8.7).

#[cfg(test)]
pub(crate) mod book;
pub(crate) mod fast;

pub(crate) use fast::inverse;
