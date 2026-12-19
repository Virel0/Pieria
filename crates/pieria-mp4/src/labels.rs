//! Each track's name and roles from its user data (`trak`'s `udta`): the `name` atom, the
//! track's name as text, as Apple's QuickTime File Format lists user data types and as ffmpeg's
//! writer writes it; and `kind` atoms, each four bytes of version and flags, a scheme and a
//! value, both ended by a zero, as observed in ffmpeg's files (`docs/observations/mp4-track-labels.md`).

use pieria_core::{Error, Limits, Source};

use crate::atom::{Reader, children, read_body};
use crate::movie::top_level;
use crate::track::long_times;

/// What a track's user data says of it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Labels {
    /// The track's ID.
    pub track: u32,
    /// Its name, if it has one.
    pub name: Option<String>,
    /// Its roles, as (scheme, value) pairs, such as `("urn:mpeg:dash:role:2011",
    /// "commentary")`, in the file's order.
    pub kinds: Vec<(String, String)>,
}

/// The most roles kept per track.
const MAX_KINDS: usize = 32;

/// Each track's labels, for the tracks with a track header, in the movie's order, within
/// `limits`; none for a file without a movie atom.
pub fn labels<S: Source + ?Sized>(source: &S, limits: &Limits) -> Result<Vec<Labels>, Error> {
    let (_, moov) = top_level(source, limits)?;
    let Some(moov) = moov else {
        return Ok(Vec::new());
    };
    let body = read_body(source, &moov, limits)?;
    let mut out = Vec::new();
    for trak in children(&body, moov.data_at).map_while(Result::ok) {
        if &trak.kind != b"trak" {
            continue;
        }
        let count = u64::try_from(out.len()).unwrap_or(u64::MAX);
        limits.elements(count.saturating_add(1), trak.at)?;
        let mut labels = Labels::default();
        let mut found = false;
        for child in children(trak.body, trak.at).map_while(Result::ok) {
            match &child.kind {
                b"tkhd" => {
                    if let Ok(id) = track_id(child.body, child.at) {
                        labels.track = id;
                        found = true;
                    }
                }
                b"udta" => user_data(&mut labels, child.body, child.at),
                _ => {}
            }
        }
        if found {
            out.push(labels);
        }
    }
    Ok(out)
}

/// A track header's track ID.
fn track_id(body: &[u8], at: u64) -> Result<u32, Error> {
    let mut r = Reader::new(body, at);
    let (version, _) = r.version_and_flags()?;
    r.skip(if long_times(version, at)? { 16 } else { 8 })?; // creation and modification times
    r.u32()
}

/// Reads a track's user data into `labels`.
fn user_data(labels: &mut Labels, body: &[u8], at: u64) {
    for atom in children(body, at.saturating_add(8)).map_while(Result::ok) {
        match &atom.kind {
            b"name" if labels.name.is_none() => {
                let text = atom.body.split(|&b| b == 0).next().unwrap_or_default();
                labels.name = String::from_utf8(text.to_vec())
                    .ok()
                    .filter(|n| !n.is_empty());
            }
            b"kind" if labels.kinds.len() < MAX_KINDS => {
                let mut strings = atom.body.get(4..).unwrap_or_default().split(|&b| b == 0);
                let mut text =
                    || String::from_utf8_lossy(strings.next().unwrap_or_default()).into_owned();
                let (scheme, value) = (text(), text());
                if !scheme.is_empty() {
                    labels.kinds.push((scheme, value));
                }
            }
            _ => {}
        }
    }
}
