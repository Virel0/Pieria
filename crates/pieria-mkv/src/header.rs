//! The EBML header every Matroska file starts with (RFC 8794, section 11.2).

use pieria_core::Error;

use crate::ebml::{children, string, uint};
use crate::ids;

/// Which of the two document types built on Matroska a file is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DocType {
    /// Matroska.
    Matroska,
    /// WebM, a subset of Matroska.
    WebM,
}

/// The newest Matroska version this reader knows: version 4, RFC 9559's.
const NEWEST_VERSION: u64 = 4;

/// What the EBML header says: the document type and the version written.
pub(crate) fn parse(body: &[u8], at: u64) -> Result<(DocType, u64), Error> {
    let mut doc_type = None;
    let mut version = 1;
    let mut read_version = 1;
    for child in children(body, at) {
        let child = child?;
        let (b, at) = (child.body, child.at);
        match child.id {
            ids::EBML_READ_VERSION if uint(b, at)? != 1 => {
                return Err(unsupported(at, "an EBML read version other than 1"));
            }
            ids::EBML_MAX_ID_LENGTH if uint(b, at)? > 4 => {
                return Err(unsupported(at, "element IDs longer than four bytes"));
            }
            ids::EBML_MAX_SIZE_LENGTH if uint(b, at)? > 8 => {
                return Err(unsupported(at, "element sizes longer than eight bytes"));
            }
            ids::DOC_TYPE => doc_type = Some(string(b, at)?),
            ids::DOC_TYPE_VERSION => version = uint(b, at)?,
            ids::DOC_TYPE_READ_VERSION => read_version = uint(b, at)?,
            _ => {}
        }
    }
    let doc_type = match doc_type.as_deref() {
        Some("matroska") => DocType::Matroska,
        Some("webm") => DocType::WebM,
        _ => {
            return Err(unsupported(
                at,
                "a document type other than Matroska or WebM",
            ));
        }
    };
    if read_version > NEWEST_VERSION {
        return Err(unsupported(at, "a Matroska version newer than 4"));
    }
    Ok((doc_type, version))
}

fn unsupported(at: u64, what: &'static str) -> Error {
    Error::Unsupported { at, what }
}

#[cfg(test)]
mod tests;
