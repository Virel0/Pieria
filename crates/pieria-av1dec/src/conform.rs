//! A mark, kept in tests only, that the stream being decoded broke a requirement of bitstream
//! conformance for which the specification defines no result: the tests' crafted streams are
//! checked for it, as other decoders needn't agree on such a stream.

#[cfg(test)]
thread_local! {
    static BROKEN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Notes that the stream isn't conformant.
#[inline(always)]
pub(crate) fn broken() {
    #[cfg(test)]
    BROKEN.with(|flag| flag.set(true));
}

/// Whether a stream decoded on this thread since the last call wasn't conformant.
#[cfg(test)]
pub(crate) fn take() -> bool {
    BROKEN.with(|flag| flag.replace(false))
}
