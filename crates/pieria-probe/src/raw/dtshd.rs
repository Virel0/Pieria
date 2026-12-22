//! A DTS-HD file's chunk directory and first audio presentation. See
//! `docs/observations/dts-hd-files.md` for the fields confirmed against ffprobe.

use pieria_core::{Error, Limits, Source, read_exact_at};
use pieria_headers::dts;

use super::{Described, duration_ns, frames};
use crate::audio;
use crate::{Codec, Container, DtsHdHeader};

/// Directory lengths are 64-bit. Skip unknown chunks by offset and bound the
/// number of reads even for empty chunks on a remote source.
pub(super) fn read<S: Source + ?Sized>(
    source: &S,
    limits: &Limits,
) -> Result<(Described, DtsHdHeader), Error> {
    let mut at = 0;
    let mut header = None;
    for index in 0..64 {
        limits.elements(index + 1, at)?;
        let mut chunk = [0; 16];
        read_exact_at(source, at, &mut chunk)?;
        let (name, length) = chunk.split_at(8);
        let size = u64::from_be_bytes(*length.first_chunk().ok_or(Error::Truncated { at })?);
        let body = at.checked_add(16).ok_or(Error::Truncated { at })?;
        let end = body.checked_add(size).ok_or(Error::Truncated { at })?;
        if source.size().is_some_and(|n| end > n) {
            return Err(Error::Truncated { at });
        }
        match name {
            b"DTSHDHDR" if index == 0 && size >= 16 => {}
            _ if index == 0 => return Err(invalid(at)),
            b"AUPR-HDR" if header.is_none() => {
                if size < 12 {
                    return Err(invalid(at));
                }
                let mut data = [0; 12];
                read_exact_at(source, body, &mut data)?;
                let [_, _, _, a, b, c, d, e, f, g, h, i] = data;
                header = Some(DtsHdHeader {
                    sample_rate: u32::from_be_bytes([0, a, b, c]),
                    frames: u32::from_be_bytes([d, e, f, g]),
                    samples_per_frame: u16::from_be_bytes([h, i]),
                });
            }
            b"STRMDATA" => {
                let header = header.ok_or(invalid(at))?;
                let samples = u64::from(header.frames) * u64::from(header.samples_per_frame);
                let duration = duration_ns(samples, header.sample_rate)
                    .filter(|&n| n > 0)
                    .ok_or(invalid(at))?;
                let len = limits.allocation(size.min(frames::START as u64), body)?;
                let mut prefix = vec![0; len];
                read_exact_at(source, body, &mut prefix)?;
                let frame = dts::describe(&prefix)?;
                if frame.size() > len {
                    return Err(Error::Truncated { at: body });
                }
                let audio = audio::dts_frame(&frame);
                let d = Described {
                    container: Container::Dts,
                    codec: Codec::Dts,
                    audio,
                    duration_ns: Some(duration),
                    start_ns: Some(0),
                };
                return Ok((d, header));
            }
            _ => {}
        }
        at = end;
    }
    Err(invalid(at))
}

fn invalid(at: u64) -> Error {
    Error::Invalid {
        at,
        what: "a DTS-HD file without a valid presentation and stream",
    }
}

#[cfg(test)]
mod tests;
