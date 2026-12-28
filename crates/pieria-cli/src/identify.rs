//! `pieria identify FILE [--full]`: what a file really is, as [`pieria_identify::identify`]
//! reports it, printed in one line of JSON (`docs/decisions/identify.md`).

use std::ffi::OsString;
use std::path::Path;

use pieria_core::Limits;
use pieria_identify::Depth;

use crate::{Failure, USAGE, failure, open, print_json};

/// Runs the command on its arguments after `identify`.
pub(crate) fn run(args: &[OsString]) -> Result<(), Failure> {
    let (path, depth) = match args {
        [path] if path != "--full" => (path, Depth::StartAndEnd),
        [path, full] | [full, path] if full == "--full" => (path, Depth::Everything),
        _ => return Err(Failure::new(2, USAGE.trim_end())),
    };
    let file = open(path)?;
    let extension = Path::new(path).extension().and_then(|e| e.to_str());
    let report =
        pieria_identify::identify(&file, extension, depth, &Limits::default()).map_err(failure)?;
    print_json(&report)
}

#[cfg(test)]
mod tests;
