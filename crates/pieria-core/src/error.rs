use std::fmt;

/// Why Pieria couldn't do what it was asked.
///
/// An error says what is wrong and where in the data, never anything the data contains: its
/// descriptions are fixed strings in Pieria's code, so a file's path, title or tags can't reach
/// a log through it.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Error {
    /// The data ended at byte `at` while more was expected.
    Truncated {
        /// Where the data ran out, in bytes from the start of what was being read.
        at: u64,
    },
    /// The data at byte `at` breaks its format's rules.
    Invalid {
        /// Where, in bytes from the start of what was being read.
        at: u64,
        /// Which rule.
        what: &'static str,
    },
    /// The data at byte `at` is valid, but uses something Pieria doesn't handle.
    Unsupported {
        /// Where, in bytes from the start of what was being read.
        at: u64,
        /// What it uses.
        what: &'static str,
    },
    /// The data at byte `at` asks for more than the [`Limits`](crate::Limits) allow.
    TooLarge {
        /// Where, in bytes from the start of what was being read.
        at: u64,
        /// Which limit.
        limit: Limit,
    },
    /// Reading the source at byte `at` failed.
    Read {
        /// Where the read started.
        at: u64,
        /// What kind of failure the source reported.
        kind: std::io::ErrorKind,
    },
    /// A thread Pieria started for the job couldn't be started, or stopped before its work was
    /// done: a fault of the machine or of Pieria, not of the data (`docs/decisions/threads.md`).
    Thread,
}

/// Which of the [`Limits`](crate::Limits) a file went past.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Limit {
    /// The bytes one allocation may take.
    Allocation,
    /// The entries one table or list may hold.
    Elements,
    /// How deeply structures may nest.
    Depth,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Truncated { at } => write!(f, "the data ends early, at byte {at}"),
            Self::Invalid { at, what } => write!(f, "invalid data at byte {at}: {what}"),
            Self::Unsupported { at, what } => write!(f, "unsupported at byte {at}: {what}"),
            Self::TooLarge { at, limit } => {
                let limit = match limit {
                    Limit::Allocation => "the memory one allocation may take",
                    Limit::Elements => "the entries one table may hold",
                    Limit::Depth => "how deeply structures may nest",
                };
                write!(f, "the data at byte {at} goes past {limit}")
            }
            Self::Read { at, kind } => write!(f, "reading at byte {at} failed: {kind}"),
            Self::Thread => f.write_str("a thread of the job couldn't start or stopped early"),
        }
    }
}

impl std::error::Error for Error {}
