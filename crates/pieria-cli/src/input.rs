//! Opening a file whose audio a command decodes: with a WavPack file (`*.wv`), the correction
//! file beside it (the same name with `.wvc`), if there is one, as WavPack's own tools take it,
//! so that a hybrid file decodes losslessly (`docs/decisions/wavpack-hybrid.md`).

use std::ffi::OsString;
use std::fs::File;
use std::io;
use std::ops::Deref;

use pieria_core::Source;

use crate::{Failure, open};

/// An input file, with its companion where it has one.
pub(crate) struct Input {
    file: File,
    companion: Option<File>,
}

impl Deref for Input {
    type Target = File;

    fn deref(&self) -> &File {
        &self.file
    }
}

impl Source for Input {
    fn size(&self) -> Option<u64> {
        self.file.size()
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
        Source::read_at(&self.file, offset, buf)
    }

    fn companion(&self) -> Option<&(dyn Source + Sync)> {
        self.companion.as_ref().map(|c| c as &(dyn Source + Sync))
    }
}

/// Opens `path`, and its WavPack correction file where `path` names a WavPack file and one is
/// beside it.
pub(crate) fn open_audio(path: &OsString) -> Result<Input, Failure> {
    let file = open(path)?;
    let companion = correction_path(path).and_then(|c| File::open(c).ok());
    Ok(Input { file, companion })
}

/// Where a WavPack file's correction file would be: its name with a `c` after its `.wv`
/// (`C` after `.WV`).
fn correction_path(path: &OsString) -> Option<OsString> {
    let bytes = path.as_encoded_bytes();
    let (_, tail) = bytes.split_at_checked(bytes.len().checked_sub(3)?)?;
    let c = match tail {
        b".wv" => "c",
        b".WV" => "C",
        _ => return None,
    };
    let mut correction = path.clone();
    correction.push(c);
    Some(correction)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wavpack_files_correction_file_adds_a_c() {
        let path = |p: &str| correction_path(&OsString::from(p));
        assert_eq!(path("a/song.wv"), Some(OsString::from("a/song.wvc")));
        assert_eq!(path("SONG.WV"), Some(OsString::from("SONG.WVC")));
        assert_eq!(path("song.wvc"), None);
        assert_eq!(path("song.flac"), None);
        assert_eq!(path("wv"), None);
    }
}
