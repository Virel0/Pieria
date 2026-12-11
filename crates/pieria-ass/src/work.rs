//! Counts of the work the renderer does, kept only when testing, so tests can bound the work
//! itself rather than the time it takes, which depends on the machine and the build. Each
//! thread counts its own, as tests run on threads of their own.

/// Work done since the counts were last taken.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Work {
    /// Points added to glyph paths.
    pub(crate) points: u64,
    /// Pixels painted, over every look and layer.
    pub(crate) painted: u64,
    /// Boxes looked at while placing events apart.
    pub(crate) compared: u64,
    /// Looks compared or looked up while reading event text.
    pub(crate) looks: u64,
    /// Bytes of event text searched for the end of a `{…}` block.
    pub(crate) scanned: u64,
}

#[cfg(test)]
thread_local! {
    static WORK: std::cell::Cell<Work> = const {
        std::cell::Cell::new(Work {
            points: 0,
            painted: 0,
            compared: 0,
            looks: 0,
            scanned: 0,
        })
    };
}

/// Adds to the counts, when testing; does nothing otherwise.
#[cfg_attr(not(test), allow(unused_variables))]
pub(crate) fn count(f: impl FnOnce(&mut Work)) {
    #[cfg(test)]
    WORK.with(|w| {
        let mut work = w.get();
        f(&mut work);
        w.set(work);
    });
}

/// The counts since they were last taken, starting again from zero.
#[cfg(test)]
pub(crate) fn take() -> Work {
    WORK.with(|w| w.take())
}
