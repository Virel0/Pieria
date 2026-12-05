//! `pieria fonts FILE [DIR]`: the fonts attached to a Matroska file, listed as JSON, and with
//! `DIR`, saved there as `font{index}`, each under a name Pieria makes, never the stored one.

use std::ffi::OsString;
use std::io::Write;

use pieria_core::{Error, Limits};
use pieria_subs::fonts::Font;

use crate::{Failure, failure, open, print_json};

/// Lists the file's fonts and, with `dir`, saves them there.
pub(crate) fn run(path: &OsString, dir: Option<&OsString>) -> Result<(), Failure> {
    let file = open(path)?;
    let limits = Limits::default();
    let report = pieria_probe::probe(&file, &limits).map_err(failure)?;
    let mkv = match report.container {
        pieria_probe::Container::Matroska | pieria_probe::Container::WebM => {
            Some(pieria_mkv::read(&file, &limits).map_err(failure)?)
        }
        // Only Matroska carries attached files.
        _ => None,
    };
    let attachments = mkv
        .as_ref()
        .map(|m| m.attachments.as_slice())
        .unwrap_or_default();
    let first = report.streams.len();
    let fonts = pieria_subs::fonts::fonts(attachments.iter().enumerate().map(|(i, a)| {
        (
            first.saturating_add(i),
            a.name.as_str(),
            a.media_type.as_str(),
            a.size,
        )
    }));
    if let Some(dir) = dir {
        for font in &fonts {
            let Some(attachment) = font
                .index
                .checked_sub(first)
                .and_then(|i| attachments.get(i))
            else {
                continue;
            };
            // A font past the limits isn't one a player is offered; it's left out.
            let data = match pieria_mkv::read_attachment(&file, attachment, &limits) {
                Ok(data) => data,
                Err(Error::TooLarge { .. }) => continue,
                Err(e) => return Err(failure(e)),
            };
            let target = std::path::Path::new(dir).join(format!("font{}", font.index));
            std::fs::File::create(target)
                .and_then(|mut f| f.write_all(&data))
                .map_err(|e| Failure::new(1, format!("can't save a font: {}", e.kind())))?;
        }
    }
    let listed: Vec<serde_json::Value> = fonts.iter().map(json).collect();
    print_json(&listed)
}

/// A font as Melete lists it: `index`, `file_name`, `mime_type` and `size`.
fn json(font: &Font) -> serde_json::Value {
    serde_json::json!({
        "index": font.index,
        "file_name": font.file_name,
        "mime_type": font.mime_type,
        "size": font.size,
    })
}
